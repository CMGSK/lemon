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

/// Picks the best local IP to bind our WebRTC UDP socket to.
/// Uses `127.0.0.1` for local servers (`127.0.0.1` / `localhost`) and the
/// OS-routed LAN interface IP otherwise.
pub fn local_bind_ip(signaling_url: &str) -> IpAddr {
    if is_loopback_url(signaling_url) {
        return IpAddr::V4(Ipv4Addr::LOCALHOST);
    }
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|sock| {
            sock.connect("1.1.1.1:53")?;
            sock.local_addr()
        })
        .map(|addr| addr.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

pub fn is_loopback_url(url: &str) -> bool {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]")
}

/// Queries the first reachable STUN server in `urls` on `socket` and returns
/// our public reflexive `SocketAddr`, if discovered within a short timeout.
pub async fn discover_srflx(socket: &UdpSocket, urls: &[String]) -> Option<SocketAddr> {
    let mut txn_id = [0u8; 12];
    for byte in &mut txn_id {
        *byte = fastrand::u8(..);
    }
    let req = build_binding_request(txn_id);

    let mut targets = Vec::new();
    for url in urls {
        if let Some(host_port) = parse_stun_url(url)
            && let Ok(addrs) = lookup_host(&host_port).await
        {
            for addr in addrs {
                if addr.is_ipv4() == socket.local_addr().ok().is_some_and(|a| a.is_ipv4()) {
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

    let mut buf = [0u8; 512];
    let deadline = tokio::time::Instant::now() + Duration::from_millis(600);
    while let Ok(Ok((n, _src))) =
        tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await
    {
        if let Some(mapped) = parse_binding_response(&buf[..n], txn_id) {
            return Some(mapped);
        }
    }
    None
}

fn parse_stun_url(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("stun:")
        .or_else(|| url.strip_prefix("turn:"))?;
    let host_port = rest.split('?').next()?.trim();
    if host_port.is_empty() {
        return None;
    }
    if host_port.contains(':') {
        Some(host_port.to_owned())
    } else {
        Some(format!("{host_port}:3478"))
    }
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
