//! Minimal RFC 5389 STUN Binding client over a bound UDP socket so `str0m`
//! peers can gather server-reflexive (`srflx`) ICE candidates for real
//! internet LiveKit servers behind NAT.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use tokio::net::{UdpSocket, lookup_host};

const STUN_BINDING_REQUEST: u16 = 0x0001;
const STUN_BINDING_RESPONSE: u16 = 0x0101;
const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
const ATTR_MAPPED_ADDRESS: u16 = 0x0001;
const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;

/// Use the route to the signaling host, including VPNs and IPv6 loopback.
pub async fn local_bind_ip(raw: &str) -> anyhow::Result<IpAddr> {
    let url = reqwest::Url::parse(raw)?;
    let host = url
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("missing signaling host"))?
        .trim_matches(['[', ']']);
    if host == "localhost" {
        return Ok(Ipv4Addr::LOCALHOST.into());
    }
    let addresses = tokio::time::timeout(
        Duration::from_secs(3),
        lookup_host((host, url.port_or_known_default().unwrap_or(443))),
    )
    .await??;
    for addr in addresses {
        let local = if addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        if let Ok(sock) = UdpSocket::bind(local).await
            && sock.connect(addr).await.is_ok()
        {
            return Ok(sock.local_addr()?.ip());
        }
    }
    anyhow::bail!("no route to signaling host")
}

/// Only consume responses to our binding request. The peer loop owns the
/// socket and continues to process ICE and RTP during discovery.
pub struct Probe {
    targets: Vec<SocketAddr>,
    txn_id: [u8; 12],
}
impl Probe {
    pub fn response(&self, src: SocketAddr, buf: &[u8]) -> Option<SocketAddr> {
        if self.targets.contains(&src) {
            parse_binding_response(buf, self.txn_id)
        } else {
            None
        }
    }
}
pub async fn probe(socket: &UdpSocket, urls: &[String]) -> Option<Probe> {
    use futures::StreamExt as _;
    use ring::rand::SecureRandom;

    let mut txn_id = [0u8; 12];
    ring::rand::SystemRandom::new().fill(&mut txn_id).ok()?;
    let req = build_binding_request(txn_id);
    let want_v4 = socket.local_addr().ok().is_some_and(|a| a.is_ipv4());

    // Resolve all candidate STUN endpoints concurrently so one slow DNS host
    // cannot starve the 1s probe timeout.
    let mut lookups = futures::stream::FuturesUnordered::new();
    for host_port in urls.iter().filter_map(|url| parse_stun_url(url)).take(6) {
        lookups.push(async move { lookup_host(host_port).await.ok() });
    }
    let mut targets = Vec::new();
    while let Some(result) = lookups.next().await {
        if let Some(addrs) = result {
            for addr in addrs {
                if addr.is_ipv4() == want_v4 {
                    targets.push(addr);
                    break;
                }
            }
        }
        if targets.len() >= 3 {
            break;
        }
    }
    if targets.is_empty() {
        return None;
    }

    for &target in &targets {
        let _ = socket.send_to(&req, target).await;
    }

    Some(Probe { targets, txn_id })
}

fn parse_stun_url(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("stun:")
        .or_else(|| url.strip_prefix("turn:"))?;
    let parsed = reqwest::Url::parse(&format!("stun://{rest}")).ok()?;
    if !matches!(parsed.query(), None | Some("transport=udp")) {
        return None;
    }
    Some(format!(
        "{}:{}",
        parsed.host_str()?,
        parsed.port().unwrap_or(3478)
    ))
}

pub fn build_binding_request(txn_id: [u8; 12]) -> [u8; 20] {
    let mut pkt = [0u8; 20];
    pkt[0..2].copy_from_slice(&STUN_BINDING_REQUEST.to_be_bytes());
    pkt[2..4].copy_from_slice(&0u16.to_be_bytes());
    pkt[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    pkt[8..20].copy_from_slice(&txn_id);
    pkt
}

pub fn parse_binding_response(pkt: &[u8], expected_txn: [u8; 12]) -> Option<SocketAddr> {
    if pkt.len() < 20 {
        return None;
    }
    let msg_type = u16::from_be_bytes([pkt[0], pkt[1]]);
    let msg_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    let cookie = u32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
    if msg_type != STUN_BINDING_RESPONSE
        || cookie != STUN_MAGIC_COOKIE
        || pkt[8..20] != expected_txn
        || pkt.len() < 20 + msg_len
    {
        return None;
    }

    let mut pos = 20;
    let end = 20 + msg_len;
    let mut fallback = None;
    while pos + 4 <= end {
        let attr_type = u16::from_be_bytes([pkt[pos], pkt[pos + 1]]);
        let attr_len = u16::from_be_bytes([pkt[pos + 2], pkt[pos + 3]]) as usize;
        pos += 4;
        if pos + attr_len > end {
            break;
        }
        let val = &pkt[pos..pos + attr_len];
        if attr_type == ATTR_XOR_MAPPED_ADDRESS {
            if let Some(addr) = decode_xor_mapped(val, &expected_txn) {
                return Some(addr);
            }
        } else if attr_type == ATTR_MAPPED_ADDRESS && fallback.is_none() {
            fallback = decode_mapped(val);
        }
        // STUN attributes are padded to 4-byte boundaries.
        pos += (attr_len + 3) & !3;
    }
    fallback
}

fn decode_xor_mapped(val: &[u8], txn_id: &[u8; 12]) -> Option<SocketAddr> {
    if val.len() < 8 {
        return None;
    }
    let family = val[1];
    let xport = u16::from_be_bytes([val[2], val[3]]) ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
    match family {
        0x01 if val.len() >= 8 => {
            let xip = u32::from_be_bytes([val[4], val[5], val[6], val[7]]) ^ STUN_MAGIC_COOKIE;
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(xip)), xport))
        }
        0x02 if val.len() >= 20 => {
            let mut mask = [0u8; 16];
            mask[0..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
            mask[4..16].copy_from_slice(txn_id);
            let mut ip = [0u8; 16];
            for i in 0..16 {
                ip[i] = val[4 + i] ^ mask[i];
            }
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(ip)), xport))
        }
        _ => None,
    }
}

fn decode_mapped(val: &[u8]) -> Option<SocketAddr> {
    if val.len() < 8 {
        return None;
    }
    let family = val[1];
    let port = u16::from_be_bytes([val[2], val[3]]);
    match family {
        0x01 if val.len() >= 8 => {
            let ip = Ipv4Addr::new(val[4], val[5], val[6], val[7]);
            Some(SocketAddr::new(IpAddr::V4(ip), port))
        }
        0x02 if val.len() >= 20 => {
            let mut ip = [0u8; 16];
            ip.copy_from_slice(&val[4..20]);
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(ip)), port))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stun_xor_mapped_ipv4_roundtrips() {
        let txn = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let mut resp = Vec::new();
        resp.extend_from_slice(&STUN_BINDING_RESPONSE.to_be_bytes());
        resp.extend_from_slice(&12u16.to_be_bytes());
        resp.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
        resp.extend_from_slice(&txn);
        // XOR-MAPPED-ADDRESS for 203.0.113.42:54321
        resp.extend_from_slice(&ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
        resp.extend_from_slice(&8u16.to_be_bytes());
        resp.push(0);
        resp.push(0x01);
        let xport = 54321u16 ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
        resp.extend_from_slice(&xport.to_be_bytes());
        let xip = u32::from(Ipv4Addr::new(203, 0, 113, 42)) ^ STUN_MAGIC_COOKIE;
        resp.extend_from_slice(&xip.to_be_bytes());

        let parsed = parse_binding_response(&resp, txn).unwrap();
        assert_eq!(parsed, "203.0.113.42:54321".parse::<SocketAddr>().unwrap());
    }
}
