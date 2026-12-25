use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio::time::timeout;

use crate::address::is_public;
use crate::hosts::{AllowList, HostName};
use crate::network::Network;
use crate::relay::relay;
use crate::request::{Connect, RequestError, read_connect};

const ACCEPT_PAUSE: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub connections: usize,
    pub request: Duration,
    pub resolve: Duration,
    pub connect: Duration,
    pub idle: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: 256,
            request: Duration::from_secs(10),
            resolve: Duration::from_secs(10),
            connect: Duration::from_secs(10),
            idle: Duration::from_secs(15 * 60),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("bad request: {0}")]
    Request(#[from] RequestError),
    #[error("request took too long")]
    RequestTimeout,
    #[error("host is not on the allowlist")]
    HostNotAllowed,
    #[error("name does not resolve")]
    Unresolved,
    #[error("name resolves to a private address")]
    PrivateAddress,
    #[error("host cannot be reached")]
    Unreachable,
}

impl Refusal {
    const fn response(self) -> &'static str {
        match self {
            Self::Request(RequestError::Method) => {
                "HTTP/1.1 405 Method Not Allowed\r\nAllow: CONNECT\r\nProxy-Status: node-egress; error=http_request_denied\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            }
            Self::Request(_) | Self::RequestTimeout => {
                "HTTP/1.1 400 Bad Request\r\nProxy-Status: node-egress; error=http_request_error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            }
            Self::HostNotAllowed => {
                "HTTP/1.1 403 Forbidden\r\nProxy-Status: node-egress; error=http_request_denied\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            }
            Self::PrivateAddress => {
                "HTTP/1.1 403 Forbidden\r\nProxy-Status: node-egress; error=destination_ip_prohibited\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            }
            Self::Unresolved => {
                "HTTP/1.1 502 Bad Gateway\r\nProxy-Status: node-egress; error=dns_error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            }
            Self::Unreachable => {
                "HTTP/1.1 502 Bad Gateway\r\nProxy-Status: node-egress; error=destination_unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            }
        }
    }
}

pub struct Proxy<N> {
    allowed: AllowList,
    network: N,
    limits: Limits,
}

impl<N: Network> Proxy<N> {
    #[must_use]
    pub const fn new(allowed: AllowList, network: N, limits: Limits) -> Self {
        Self {
            allowed,
            network,
            limits,
        }
    }

    pub async fn serve(self: Arc<Self>, listener: TcpListener) {
        let slots = Arc::new(Semaphore::new(self.limits.connections));
        loop {
            let Ok(slot) = Arc::clone(&slots).acquire_owned().await else {
                return;
            };
            match listener.accept().await {
                Ok((stream, _)) => {
                    let proxy = Arc::clone(&self);
                    tokio::spawn(async move {
                        proxy.handle(stream).await;
                        drop(slot);
                    });
                }
                Err(error) => {
                    tracing::warn!(%error, "accept failed");
                    tokio::time::sleep(ACCEPT_PAUSE).await;
                }
            }
        }
    }

    pub async fn handle(&self, mut client: impl AsyncRead + AsyncWrite + Unpin) {
        let request = match timeout(self.limits.request, read_connect(&mut client)).await {
            Ok(Ok(request)) => request,
            Ok(Err(error)) => return self.refuse(client, None, error.into()).await,
            Err(_) => return self.refuse(client, None, Refusal::RequestTimeout).await,
        };
        let mut upstream = match self.open(&request.host).await {
            Ok(upstream) => upstream,
            Err(refusal) => return self.refuse(client, Some(&request.host), refusal).await,
        };
        tracing::info!(host = %request.host, result = "allowed", "connect");
        let greeted = timeout(self.limits.request, async {
            client
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await?;
            upstream.write_all(&request.early_data).await
        })
        .await;
        if !matches!(greeted, Ok(Ok(()))) {
            return;
        }
        if let Err(error) = relay(client, upstream, self.limits.idle).await {
            tracing::debug!(host = %request.host, kind = ?error.kind(), "tunnel ended");
        }
    }

    async fn open(&self, host: &HostName) -> Result<N::Stream, Refusal> {
        if !self.allowed.allows(host) {
            return Err(Refusal::HostNotAllowed);
        }
        let addresses = timeout(self.limits.resolve, self.network.resolve(host))
            .await
            .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
            .map_err(|_| Refusal::Unresolved)?;
        if addresses.is_empty() {
            return Err(Refusal::Unresolved);
        }
        if !addresses.iter().copied().all(is_public) {
            return Err(Refusal::PrivateAddress);
        }
        let attempts = async {
            for address in addresses {
                let target = SocketAddr::new(address, Connect::PORT);
                if let Ok(stream) = self.network.connect(target).await {
                    return Some(stream);
                }
            }
            None
        };
        timeout(self.limits.connect, attempts)
            .await
            .ok()
            .flatten()
            .ok_or(Refusal::Unreachable)
    }

    async fn refuse(
        &self,
        mut client: impl AsyncWrite + Unpin,
        host: Option<&HostName>,
        refusal: Refusal,
    ) {
        tracing::warn!(
            host = host.map(HostName::as_str),
            result = "refused",
            reason = %refusal,
            "connect"
        );
        let _sent = timeout(self.limits.request, async {
            client.write_all(refusal.response().as_bytes()).await?;
            client.shutdown().await
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::net::IpAddr;
    use std::sync::Mutex;

    use tokio::io::{AsyncReadExt, DuplexStream};

    use super::*;

    #[derive(Default)]
    struct FakeNetwork {
        names: HashMap<&'static str, Vec<IpAddr>>,
        dead: Vec<IpAddr>,
        dialled: Mutex<Vec<SocketAddr>>,
        servers: Mutex<Vec<DuplexStream>>,
        silent: bool,
    }

    impl Network for FakeNetwork {
        type Stream = DuplexStream;

        async fn resolve(&self, host: &HostName) -> io::Result<Vec<IpAddr>> {
            if self.silent {
                std::future::pending::<()>().await;
            }
            self.names
                .get(host.as_str())
                .cloned()
                .ok_or_else(|| io::ErrorKind::NotFound.into())
        }

        async fn connect(&self, address: SocketAddr) -> io::Result<DuplexStream> {
            self.dialled.lock().expect("lock").push(address);
            if self.dead.contains(&address.ip()) {
                return Err(io::ErrorKind::ConnectionRefused.into());
            }
            let (near, far) = tokio::io::duplex(1024);
            self.servers.lock().expect("lock").push(far);
            Ok(near)
        }
    }

    fn network(names: &[(&'static str, &[&str])]) -> FakeNetwork {
        FakeNetwork {
            names: names
                .iter()
                .map(|(name, addresses)| {
                    let addresses = addresses
                        .iter()
                        .map(|address| address.parse().expect("address"))
                        .collect();
                    (*name, addresses)
                })
                .collect(),
            ..FakeNetwork::default()
        }
    }

    fn proxy(network: FakeNetwork) -> Proxy<FakeNetwork> {
        let allowed = AllowList::new(vec![
            "api.example.com".parse().expect("pattern"),
            "*.lan.example".parse().expect("pattern"),
        ]);
        Proxy::new(allowed, network, Limits::default())
    }

    async fn answer(proxy: &Proxy<FakeNetwork>, request: &str) -> String {
        let (mut client, server) = tokio::io::duplex(16 * 1024);
        client
            .write_all(request.as_bytes())
            .await
            .expect("write request");
        let mut answer = Vec::new();
        let (_, read) = tokio::join!(proxy.handle(server), client.read_to_end(&mut answer));
        read.expect("read answer");
        String::from_utf8(answer).expect("text")
    }

    #[tokio::test]
    async fn an_allowed_host_gets_a_tunnel_to_the_checked_address() {
        let proxy = proxy(network(&[("api.example.com", &["1.1.1.1"])]));
        let (mut client, server) = tokio::io::duplex(1024);
        client
            .write_all(b"CONNECT api.example.com:443 HTTP/1.1\r\n\r\nearly")
            .await
            .expect("write");
        let exchange = async {
            let mut head = [0_u8; 39];
            client.read_exact(&mut head).await.expect("head");
            assert!(head.starts_with(b"HTTP/1.1 200 "));
            let mut upstream = proxy
                .network
                .servers
                .lock()
                .expect("lock")
                .pop()
                .expect("dialled");
            let mut early = [0_u8; 5];
            upstream.read_exact(&mut early).await.expect("early");
            assert_eq!(&early, b"early");
            drop(upstream);
            drop(client);
        };
        tokio::join!(proxy.handle(server), exchange);
        assert_eq!(
            *proxy.network.dialled.lock().expect("lock"),
            ["1.1.1.1:443".parse().expect("address")]
        );
    }

    #[tokio::test]
    async fn an_unlisted_host_is_refused_before_resolution() {
        let proxy = proxy(FakeNetwork {
            silent: true,
            ..network(&[])
        });
        let text = answer(&proxy, "CONNECT evil.example:443 HTTP/1.1\r\n\r\n").await;
        assert!(text.starts_with("HTTP/1.1 403 "), "{text}");
        assert!(text.contains("error=http_request_denied"));
    }

    #[tokio::test]
    async fn a_name_with_any_private_address_is_never_dialled() {
        for addresses in [
            &["192.168.1.10"][..],
            &["1.1.1.1", "10.0.0.1"][..],
            &["127.0.0.1"][..],
            &["169.254.169.254"][..],
            &["::ffff:10.0.0.1"][..],
            &["fd00::1"][..],
        ] {
            let proxy = proxy(network(&[("ha.lan.example", addresses)]));
            let text = answer(&proxy, "CONNECT ha.lan.example:443 HTTP/1.1\r\n\r\n").await;
            assert!(text.contains("error=destination_ip_prohibited"), "{text}");
            assert!(proxy.network.dialled.lock().expect("lock").is_empty());
        }
    }

    #[tokio::test]
    async fn the_next_address_is_tried_when_one_is_dead() {
        let dead = "1.0.0.1".parse().expect("address");
        let proxy = proxy(FakeNetwork {
            dead: vec![dead],
            ..network(&[("api.example.com", &["1.0.0.1", "1.1.1.1"])])
        });
        let host = HostName::parse("api.example.com").expect("host");
        assert!(proxy.open(&host).await.is_ok());
        assert_eq!(proxy.network.dialled.lock().expect("lock").len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn failures_to_resolve_or_reach_are_gateway_errors() {
        let unknown = proxy(network(&[]));
        let request = "CONNECT api.example.com:443 HTTP/1.1\r\n\r\n";
        assert!(answer(&unknown, request).await.contains("error=dns_error"));
        let empty = proxy(network(&[("api.example.com", &[])]));
        assert!(answer(&empty, request).await.contains("error=dns_error"));
        let silent = proxy(FakeNetwork {
            silent: true,
            ..network(&[])
        });
        assert!(answer(&silent, request).await.contains("error=dns_error"));
        let dead = proxy(FakeNetwork {
            dead: vec!["1.1.1.1".parse().expect("address")],
            ..network(&[("api.example.com", &["1.1.1.1"])])
        });
        assert!(
            answer(&dead, request)
                .await
                .contains("error=destination_unavailable")
        );
    }

    #[tokio::test]
    async fn plain_http_is_refused() {
        let proxy = proxy(network(&[("api.example.com", &["1.1.1.1"])]));
        let text = answer(&proxy, "GET http://api.example.com/ HTTP/1.1\r\n\r\n").await;
        assert!(text.starts_with("HTTP/1.1 405 "));
        assert!(proxy.network.dialled.lock().expect("lock").is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_request_is_dropped() {
        let proxy = proxy(network(&[]));
        let (mut client, server) = tokio::io::duplex(1024);
        client.write_all(b"CONNECT ").await.expect("write");
        proxy.handle(server).await;
        let mut text = String::new();
        client.read_to_string(&mut text).await.expect("read");
        assert!(text.starts_with("HTTP/1.1 400 "));
    }
}
