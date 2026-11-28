use std::net::SocketAddr;
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use crate::config::EgressConfig;

const MAX_HEAD: usize = 8 * 1024;
const ESTABLISHED: &[u8] = b"HTTP/1.1 200 Connection Established\r\n\r\n";
const FORBIDDEN: &[u8] =
    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
const BAD_GATEWAY: &[u8] =
    b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
const BAD_REQUEST: &[u8] =
    b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
}

#[must_use]
pub fn parse_connect(head: &str) -> Option<Target> {
    let line = head.lines().next()?;
    let mut parts = line.split_whitespace();
    if parts.next()? != "CONNECT" {
        return None;
    }
    let authority = parts.next()?;
    if !parts.next()?.starts_with("HTTP/1.") {
        return None;
    }
    let (host, port) = authority.rsplit_once(':')?;
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    Some(Target {
        host,
        port: port.parse().ok()?,
    })
}

#[must_use]
pub fn allowed(config: &EgressConfig, target: &Target) -> bool {
    config.allow_ports.contains(&target.port)
        && config.allow_hosts.iter().any(|pattern| {
            let pattern = pattern.to_ascii_lowercase();
            pattern
                .strip_prefix("*.")
                .map_or(target.host == pattern, |suffix| {
                    target.host.len() > suffix.len() + 1
                        && target.host.ends_with(&format!(".{suffix}"))
                })
        })
}

pub async fn ensure(config: &crate::InstanceConfig) -> std::io::Result<Option<CancellationToken>> {
    let Some(egress) = config.egress.clone() else {
        return Ok(None);
    };
    match bind(&egress).await {
        Ok((listener, _)) => {
            let stop = CancellationToken::new();
            tokio::spawn(serve(listener, Arc::new(egress), stop.clone()));
            Ok(Some(stop))
        }
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => Ok(None),
        Err(error) => Err(error),
    }
}

pub async fn bind(config: &EgressConfig) -> std::io::Result<(TcpListener, SocketAddr)> {
    let listener = TcpListener::bind(&config.listen).await?;
    let address = listener.local_addr()?;
    Ok((listener, address))
}

pub async fn serve(listener: TcpListener, config: Arc<EgressConfig>, shutdown: CancellationToken) {
    loop {
        let accepted = tokio::select! {
            () = shutdown.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((client, _)) = accepted else {
            continue;
        };
        let config = Arc::clone(&config);
        tokio::spawn(async move {
            let _ = tunnel(client, &config).await;
        });
    }
}

async fn tunnel(mut client: TcpStream, config: &EgressConfig) -> std::io::Result<()> {
    let mut head = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 1024];
    let end = loop {
        let read = client.read(&mut chunk).await?;
        if read == 0 {
            return Ok(());
        }
        head.extend_from_slice(&chunk[..read]);
        if let Some(position) = head.windows(4).position(|window| window == b"\r\n\r\n") {
            break position + 4;
        }
        if head.len() > MAX_HEAD {
            return client.write_all(BAD_REQUEST).await;
        }
    };
    let Some(target) = parse_connect(&String::from_utf8_lossy(&head[..end])) else {
        return client.write_all(BAD_REQUEST).await;
    };
    if !allowed(config, &target) {
        eprintln!(
            "{}",
            serde_json::json!({ "event": "egress_denied", "host": target.host, "port": target.port })
        );
        return client.write_all(FORBIDDEN).await;
    }
    let Ok(mut upstream) = TcpStream::connect((target.host.as_str(), target.port)).await else {
        return client.write_all(BAD_GATEWAY).await;
    };
    client.write_all(ESTABLISHED).await?;
    if end < head.len() {
        upstream.write_all(&head[end..]).await?;
    }
    tokio::io::copy_bidirectional(&mut client, &mut upstream).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(hosts: &[&str]) -> EgressConfig {
        EgressConfig {
            listen: "127.0.0.1:0".into(),
            allow_hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            allow_ports: vec![443],
        }
    }

    #[test]
    fn parses_connect_requests_only() {
        assert_eq!(
            parse_connect("CONNECT Api.Example.com:443 HTTP/1.1\r\nHost: x\r\n\r\n"),
            Some(Target {
                host: "api.example.com".into(),
                port: 443
            })
        );
        assert_eq!(
            parse_connect("GET http://example.com/ HTTP/1.1\r\n\r\n"),
            None
        );
        assert_eq!(parse_connect("CONNECT example.com HTTP/1.1\r\n\r\n"), None);
        assert_eq!(parse_connect("CONNECT :443 HTTP/1.1\r\n\r\n"), None);
    }

    #[test]
    fn allowlist_matches_exact_hosts_suffixes_and_ports() {
        let config = config(&["api.example.com", "*.chat.example.org"]);
        let target = |host: &str, port| Target {
            host: host.into(),
            port,
        };
        assert!(allowed(&config, &target("api.example.com", 443)));
        assert!(!allowed(&config, &target("api.example.com", 80)));
        assert!(!allowed(&config, &target("evil-api.example.com", 443)));
        assert!(allowed(&config, &target("a.chat.example.org", 443)));
        assert!(!allowed(&config, &target("chat.example.org", 443)));
        assert!(!allowed(&config, &target("xchat.example.org", 443)));
    }

    #[tokio::test]
    async fn tunnels_allowed_hosts_and_refuses_others() {
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_port = upstream.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut socket, _) = upstream.accept().await.unwrap();
            let mut buffer = [0_u8; 5];
            socket.read_exact(&mut buffer).await.unwrap();
            socket.write_all(&buffer).await.unwrap();
        });
        let config = Arc::new(EgressConfig {
            listen: "127.0.0.1:0".into(),
            allow_hosts: vec!["localhost".into()],
            allow_ports: vec![upstream_port],
        });
        let (listener, address) = bind(&config).await.unwrap();
        let shutdown = CancellationToken::new();
        tokio::spawn(serve(listener, Arc::clone(&config), shutdown.clone()));

        let mut client = TcpStream::connect(address).await.unwrap();
        client
            .write_all(
                format!("CONNECT localhost:{upstream_port} HTTP/1.1\r\n\r\nhello").as_bytes(),
            )
            .await
            .unwrap();
        let mut reply = vec![0_u8; ESTABLISHED.len() + 5];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply[..ESTABLISHED.len()], ESTABLISHED);
        assert_eq!(&reply[ESTABLISHED.len()..], b"hello");

        let mut denied = TcpStream::connect(address).await.unwrap();
        denied
            .write_all(b"CONNECT example.com:443 HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        let mut reply = Vec::new();
        denied.read_to_end(&mut reply).await.unwrap();
        assert!(reply.starts_with(b"HTTP/1.1 403"));
        shutdown.cancel();
    }
}
