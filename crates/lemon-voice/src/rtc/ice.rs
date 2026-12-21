//! One transport per peer. Owns both socket paths, candidate discovery,
//! datagram buffers and the ICE disconnect grace period.
use super::{relay::Relay, stun};
use anyhow::{Context, Result, anyhow};
use futures::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{
    Candidate, IceConnectionState,
    net::{Protocol, Receive, Transmit},
};
use tokio::net::UdpSocket;

#[derive(Default)]
struct IceHealth(Option<Instant>);
impl IceHealth {
    fn update(&mut self, state: str0m::IceConnectionState, now: Instant) {
        if state.is_connected() {
            self.0 = None;
        } else if state.is_disconnected() {
            self.0.get_or_insert(now + Duration::from_secs(5));
        }
    }
}

#[test]
fn ice_grace_does_not_slide_and_recovery_clears_it() {
    use str0m::IceConnectionState::*;
    let mut ice = IceHealth::default();
    let now = Instant::now();
    ice.update(Disconnected, now);
    ice.update(Disconnected, now + Duration::from_secs(4));
    assert_eq!(ice.0, Some(now + Duration::from_secs(5)));
    ice.update(Completed, now);
    assert_eq!(ice.0, None);
}

enum Discovery {
    Relay(Option<Relay>),
    Probe(Option<stun::Probe>),
}
pub(super) enum Incoming<'a> {
    Candidate(Candidate),
    Packet(Receive<'a>),
    Ignored,
}

pub(super) struct IceTransport {
    socket: Arc<UdpSocket>,
    local: SocketAddr,
    discovery: FuturesUnordered<BoxFuture<'static, Discovery>>,
    probe: Option<stun::Probe>,
    relay: Option<Relay>,
    health: IceHealth,
    direct_buf: Vec<u8>,
    relay_buf: Vec<u8>,
}

impl IceTransport {
    pub(super) async fn bind(
        bind_ip: IpAddr,
        servers: &[livekit_protocol::IceServer],
    ) -> Result<(Self, Candidate)> {
        let socket = UdpSocket::bind(SocketAddr::new(bind_ip, 0))
            .await
            .context("bind UDP socket for str0m peer")?;
        tune_udp_socket(&socket);
        let local_addr = socket.local_addr()?;
        let host_candidate = Candidate::host(local_addr, Protocol::Udp)
            .map_err(|e| anyhow!("host candidate: {e}"))?;

        let socket = Arc::new(socket);
        let discovery = FuturesUnordered::<BoxFuture<'static, Discovery>>::new();
        if !servers.is_empty() {
            let servers = servers.to_vec();
            let urls: Vec<_> = servers
                .iter()
                .flat_map(|s| s.urls.iter().cloned())
                .collect();
            let probe_socket = socket.clone();
            discovery.push(Box::pin(async move {
                Discovery::Relay(Relay::gather(bind_ip, &servers).await)
            }));
            discovery.push(Box::pin(async move {
                let result =
                    tokio::time::timeout(Duration::from_secs(1), stun::probe(&probe_socket, &urls))
                        .await;
                Discovery::Probe(result.ok().flatten())
            }));
        }
        Ok((
            Self {
                socket,
                local: local_addr,
                discovery,
                probe: None,
                relay: None,
                health: Default::default(),
                direct_buf: vec![0; 65536],
                relay_buf: Vec::new(),
            },
            host_candidate,
        ))
    }
    pub(super) fn observe(&mut self, state: IceConnectionState) {
        self.health.update(state, Instant::now());
    }
    pub(super) fn relayed(&self, addr: SocketAddr) -> bool {
        self.relay.as_ref().is_some_and(|r| r.address == addr)
    }
    pub(super) async fn send(&mut self, tx: Transmit) {
        if let Some(relay) = &self.relay
            && tx.source == relay.address
        {
            relay.send(tx.contents.into(), tx.destination);
            return;
        }
        if let Err(err) = self.socket.try_send_to(&tx.contents, tx.destination)
            && err.kind() == std::io::ErrorKind::WouldBlock
        {
            let _ = self.socket.send_to(&tx.contents, tx.destination).await;
        }
    }
    fn direct(&mut self, n: usize, source: SocketAddr) -> Incoming<'_> {
        let bytes = &self.direct_buf[..n];
        if let Some(mapped) = self.probe.as_ref().and_then(|p| p.response(source, bytes)) {
            self.probe = None;
            if mapped != self.local
                && let Ok(c) = Candidate::server_reflexive(mapped, self.local, Protocol::Udp)
            {
                return Incoming::Candidate(c);
            }
            return Incoming::Ignored;
        }
        Self::packet(source, self.local, bytes)
    }
    fn packet(source: SocketAddr, local: SocketAddr, bytes: &[u8]) -> Incoming<'_> {
        Receive::new(Protocol::Udp, source, local, bytes)
            .map(Incoming::Packet)
            .unwrap_or(Incoming::Ignored)
    }
    pub(super) fn try_direct(&mut self) -> Result<Option<Incoming<'_>>> {
        match self.socket.try_recv_from(&mut self.direct_buf) {
            Ok((n, source)) => Ok(Some(self.direct(n, source))),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn discovered(&mut self, result: Discovery) -> Incoming<'static> {
        match result {
            Discovery::Probe(probe) => self.probe = probe,
            Discovery::Relay(Some(relay)) => {
                if let Ok(candidate) = Candidate::relayed(relay.address, self.local, Protocol::Udp)
                {
                    self.relay_buf.resize(65536, 0);
                    self.relay = Some(relay);
                    return Incoming::Candidate(candidate);
                }
            }
            Discovery::Relay(None) => {}
        }
        Incoming::Ignored
    }

    pub(super) async fn next(&mut self) -> Result<Incoming<'_>> {
        let deadline = self.health.0;
        tokio::select! {
            _ = async {
                if let Some(t) = deadline {tokio::time::sleep_until(t.into()).await;}
                else {std::future::pending().await}
            } => Err(anyhow!("ICE disconnected for five seconds")),
            Some(result) = self.discovery.next(), if !self.discovery.is_empty() => Ok(self.discovered(result)),
            received = async {
                let Some(relay) = &self.relay else {return std::future::pending().await};
                relay.receive(&mut self.relay_buf).await.map(|(n, from)| (n, from, relay.address))
            } => {
                let (n, source, local) = received?;
                Ok(Self::packet(source, local, &self.relay_buf[..n]))
            }
            received = self.socket.recv_from(&mut self.direct_buf) => {
                let (n, source) = received?;
                Ok(self.direct(n, source))
            }
        }
    }
}

/// Linux defaults UDP socket buffers to ~208 KiB, which can drop high-bitrate
/// video keyframes during scheduling jitter. Asking for 2 MiB eliminates burst
/// drops without exceeding `net.core.rmem_max`.
#[cfg(target_os = "linux")]
pub(super) fn tune_udp_socket(socket: &UdpSocket) {
    use std::os::fd::AsRawFd as _;
    let fd = socket.as_raw_fd();
    let size: libc::c_int = 2 * 1024 * 1024;
    let len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: `fd` is a valid open UDP socket and `size` is a valid c_int.
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            (&raw const size).cast(),
            len,
        );
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&raw const size).cast(),
            len,
        );
    }
}

#[cfg(not(target_os = "linux"))]
pub(super) fn tune_udp_socket(_socket: &UdpSocket) {}

#[tokio::test]
async fn direct_udp_and_disconnect_deadline_share_the_receive_loop() {
    let (mut transport, _) = IceTransport::bind("127.0.0.1".parse().unwrap(), &[])
        .await
        .unwrap();
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let local = transport.local;
    socket
        .send_to(&[0x80, 96, 0, 1, 0, 0, 0, 1, 0, 0, 0, 2, 7], local)
        .await
        .unwrap();
    let Incoming::Packet(packet) = tokio::time::timeout(Duration::from_secs(1), transport.next())
        .await
        .unwrap()
        .unwrap()
    else {
        panic!("expected RTP")
    };
    assert_eq!(packet.source, socket.local_addr().unwrap());
    assert_eq!(packet.destination, local);
    transport.health.0 = Some(Instant::now());
    assert!(
        tokio::time::timeout(Duration::from_secs(1), transport.next())
            .await
            .unwrap()
            .is_err()
    );
}
