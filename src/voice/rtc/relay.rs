//! TURN owns permission refresh and channel bindings. str0m sees a second UDP
//! socket whose local address is the allocation, even for TCP/TLS to the relay.
use anyhow::{Context, Result};
use livekit_protocol::IceServer;
use std::{
    io,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    sync::{Mutex, mpsc},
    time::timeout,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig as TlsConfig, RootCertStore, pki_types::ServerName},
};
use turn::client::{Client, ClientConfig};
use webrtc_util::Conn;

type Socket = Arc<dyn Conn + Send + Sync>;
type Datagram = (Vec<u8>, SocketAddr);

pub struct Relay {
    pub address: SocketAddr,
    socket: Socket,
    queue: mpsc::Sender<Datagram>,
}

impl Relay {
    pub async fn gather(ip: IpAddr, servers: &[IceServer]) -> Option<Self> {
        let attempts = servers.iter().flat_map(|s| {
            s.urls
                .iter()
                .filter_map(move |url| Endpoint::parse(url).map(|endpoint| (endpoint, s)))
        });
        // Race a bounded set so a blocked UDP listener cannot starve TLS.
        use futures::StreamExt;
        let mut pending = futures::stream::FuturesUnordered::new();
        for (endpoint, server) in attempts.take(6) {
            pending.push(timeout(
                Duration::from_secs(3),
                Self::allocate(ip, endpoint, server),
            ));
        }
        let configured = !pending.is_empty();
        while let Some(result) = pending.next().await {
            if let Ok(Ok(relay)) = result {
                return Some(relay);
            }
        }
        if configured {
            eprintln!("voice: TURN allocation unavailable, using direct ICE candidates");
        }
        None
    }

    async fn allocate(ip: IpAddr, endpoint: Endpoint, server: &IceServer) -> Result<Self> {
        let (socket, target) = endpoint.connect(ip).await?;
        let addr = target.to_string();
        let client = Session(
            Client::new(ClientConfig {
                stun_serv_addr: addr.clone(),
                turn_serv_addr: addr,
                username: server.username.clone(),
                password: server.credential.clone(),
                realm: String::new(),
                software: String::new(),
                rto_in_ms: 200,
                conn: socket,
                vnet: None,
            })
            .await?,
        );
        client.0.listen().await?;
        let socket: Socket = Arc::new(client.0.allocate().await?);
        let address = socket.local_addr()?;
        let (queue, mut outgoing) = mpsc::channel::<Datagram>(128);
        let sender = socket.clone();
        tokio::spawn(async move {
            while let Some((bytes, to)) = outgoing.recv().await {
                let _ = timeout(Duration::from_secs(1), sender.send_to(&bytes, to)).await;
                if outgoing.is_closed() {
                    break;
                }
            }
            let _ = timeout(Duration::from_secs(1), sender.close()).await;
            drop(client);
        });
        Ok(Self {
            address,
            socket,
            queue,
        })
    }

    pub fn send(&self, bytes: &[u8], to: SocketAddr) {
        let _ = self.queue.try_send((bytes.to_vec(), to));
    }

    pub async fn receive(&self, buf: &mut [u8]) -> webrtc_util::Result<(usize, SocketAddr)> {
        self.socket.recv_from(buf).await
    }
}

// Also stops the TURN listener when an allocation loses the race or times out.
struct Session(Client);
impl Drop for Session {
    fn drop(&mut self) {
        let client = self.0.clone();
        tokio::spawn(async move {
            let _ = client.close().await;
        });
    }
}

struct Endpoint {
    host: String,
    port: u16,
    tcp: bool,
    tls: bool,
}

impl Endpoint {
    fn parse(raw: &str) -> Option<Self> {
        let (scheme, rest) = raw.split_once(':')?;
        let tls = match scheme {
            "turn" => false,
            "turns" => true,
            _ => return None,
        };
        let url = reqwest::Url::parse(&format!("turn://{rest}")).ok()?;
        let tcp = match url.query() {
            None => tls,
            Some("transport=tcp") => true,
            Some("transport=udp") if !tls => false,
            _ => return None,
        };
        let host = url.host_str()?.trim_matches(['[', ']']).to_owned();
        Some(Self {
            host,
            port: url.port().unwrap_or(if tls { 5349 } else { 3478 }),
            tcp,
            tls,
        })
    }

    async fn connect(self, ip: IpAddr) -> Result<(Socket, SocketAddr)> {
        let target = tokio::net::lookup_host((self.host.as_str(), self.port))
            .await?
            .find(|addr| addr.is_ipv4() == ip.is_ipv4())
            .context("TURN address family")?;
        if !self.tcp {
            let socket = UdpSocket::bind((ip, 0)).await?;
            socket.connect(target).await?;
            return Ok((Arc::new(socket), target));
        }
        let socket = TcpStream::connect(target).await?;
        socket.set_nodelay(true)?;
        let local = socket.local_addr()?;
        if self.tls {
            let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let config = TlsConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth();
            let tls = TlsConnector::from(Arc::new(config))
                .connect(ServerName::try_from(self.host)?, socket)
                .await?;
            Ok((stream_socket(tls, local, target), target))
        } else {
            Ok((stream_socket(socket, local, target), target))
        }
    }
}

struct StreamSocket {
    reader: Mutex<Box<dyn AsyncRead + Unpin + Send>>,
    writer: Mutex<Box<dyn AsyncWrite + Unpin + Send>>,
    local: SocketAddr,
    remote: SocketAddr,
}

fn stream_socket(
    stream: impl AsyncRead + AsyncWrite + Send + 'static,
    local: SocketAddr,
    remote: SocketAddr,
) -> Socket {
    let (reader, writer) = tokio::io::split(stream);
    Arc::new(StreamSocket {
        reader: Mutex::new(Box::new(reader)),
        writer: Mutex::new(Box::new(writer)),
        local,
        remote,
    })
}

#[async_trait::async_trait]
impl Conn for StreamSocket {
    async fn connect(&self, _: SocketAddr) -> webrtc_util::Result<()> {
        Ok(())
    }
    async fn recv(&self, b: &mut [u8]) -> webrtc_util::Result<usize> {
        let mut reader = self.reader.lock().await;
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "invalid TURN stream frame");
        reader.read_exact(b.get_mut(..4).ok_or_else(bad)?).await?;
        let len = u16::from_be_bytes([b[2], b[3]]) as usize;
        let size = match b[0] >> 6 {
            0 if len.is_multiple_of(4) => 20 + len,
            1 => 4 + len.next_multiple_of(4),
            _ => return Err(bad().into()),
        };
        reader
            .read_exact(b.get_mut(4..size).ok_or_else(bad)?)
            .await?;
        Ok(size)
    }
    async fn recv_from(&self, b: &mut [u8]) -> webrtc_util::Result<(usize, SocketAddr)> {
        Ok((self.recv(b).await?, self.remote))
    }
    async fn send(&self, b: &[u8]) -> webrtc_util::Result<usize> {
        let mut writer = self.writer.lock().await;
        writer.write_all(b).await?;
        writer.flush().await?;
        Ok(b.len())
    }
    async fn send_to(&self, b: &[u8], _: SocketAddr) -> webrtc_util::Result<usize> {
        self.send(b).await
    }
    fn local_addr(&self) -> webrtc_util::Result<SocketAddr> {
        Ok(self.local)
    }
    fn remote_addr(&self) -> Option<SocketAddr> {
        Some(self.remote)
    }
    async fn close(&self) -> webrtc_util::Result<()> {
        Ok(self.writer.lock().await.shutdown().await?)
    }
    fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use turn::{
        auth::{AuthHandler, generate_auth_key},
        relay::relay_static::RelayAddressGeneratorStatic,
        server::{
            Server,
            config::{ConnConfig, ServerConfig},
        },
    };
    use webrtc_util::vnet::net::Net;

    struct Credentials;
    impl AuthHandler for Credentials {
        fn auth_handle(
            &self,
            user: &str,
            realm: &str,
            _: SocketAddr,
        ) -> Result<Vec<u8>, turn::Error> {
            assert_eq!(user, "lemon");
            Ok(generate_auth_key(user, realm, "password"))
        }
    }

    #[tokio::test]
    async fn authenticated_relay_forwards_both_directions() {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap();
        let server = Server::new(ServerConfig {
            conn_configs: vec![ConnConfig {
                conn: Arc::new(socket),
                relay_addr_generator: Box::new(RelayAddressGeneratorStatic {
                    relay_address: addr.ip(),
                    address: addr.ip().to_string(),
                    net: Arc::new(Net::new(None)),
                }),
            }],
            realm: "test".into(),
            auth_handler: Arc::new(Credentials),
            channel_bind_timeout: Duration::ZERO,
            alloc_close_notify: None,
        })
        .await
        .unwrap();
        let relay = Relay::gather(
            addr.ip(),
            &[IceServer {
                urls: vec![format!("turn:{addr}?transport=udp")],
                username: "lemon".into(),
                credential: "password".into(),
            }],
        )
        .await
        .unwrap();
        let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let remote = peer.local_addr().unwrap();
        let mut buf = [0; 128];
        timeout(Duration::from_secs(3), async {
            relay.send(b"hello", remote);
            let (n, from) = peer.recv_from(&mut buf).await.unwrap();
            assert_eq!(from, relay.address);
            assert_eq!(&buf[..n], b"hello");
            peer.send_to(b"reply", from).await.unwrap();
            let (n, from) = relay.receive(&mut buf).await.unwrap();
            assert_eq!(from, remote);
            assert_eq!(&buf[..n], b"reply");
        })
        .await
        .unwrap();
        drop(relay);
        server.close().await.unwrap();
    }

    #[tokio::test]
    async fn stream_reads_padded_channels_and_stun_separately() {
        let (client, mut peer) = tokio::io::duplex(128);
        let addr = "127.0.0.1:1".parse().unwrap();
        let socket = stream_socket(client, addr, addr);
        peer.write_all(&[0x40, 1, 0, 1, 3, 0, 0, 0]).await.unwrap();
        peer.write_all(&[0; 20]).await.unwrap();
        let mut buf = [0; 32];
        assert_eq!(socket.recv(&mut buf).await.unwrap(), 8);
        assert_eq!(socket.recv(&mut buf).await.unwrap(), 20);
        assert!(Endpoint::parse("turns:example.org?transport=udp").is_none());
        let tls = Endpoint::parse("turns:[::1]").unwrap();
        assert!(tls.tls && tls.tcp && tls.port == 5349);
    }
}
