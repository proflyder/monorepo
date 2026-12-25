use tokio::io::{AsyncRead, AsyncReadExt};

use crate::hosts::HostName;

pub const MAX_HEAD: usize = 8 * 1024;
const HTTPS: u16 = 443;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RequestError {
    #[error("connection closed before the end of the request")]
    Closed,
    #[error("request head is too long")]
    TooLong,
    #[error("request is malformed")]
    Malformed,
    #[error("only CONNECT is supported")]
    Method,
    #[error("target is not a host name")]
    Host,
    #[error("only port 443 is supported")]
    Port,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Connect {
    pub host: HostName,
    pub early_data: Vec<u8>,
}

impl Connect {
    pub const PORT: u16 = HTTPS;
}

pub async fn read_connect(stream: &mut (impl AsyncRead + Unpin)) -> Result<Connect, RequestError> {
    let mut buffer = Vec::with_capacity(1024);
    let end = loop {
        if let Some(end) = head_end(&buffer) {
            break end;
        }
        let room = MAX_HEAD
            .checked_sub(buffer.len())
            .filter(|&room| room > 0)
            .ok_or(RequestError::TooLong)?;
        let read = (&mut *stream)
            .take(room as u64)
            .read_buf(&mut buffer)
            .await
            .map_err(|_| RequestError::Closed)?;
        if read == 0 {
            return Err(RequestError::Closed);
        }
    };
    let host = parse_head(&buffer[..end])?;
    Ok(Connect {
        host,
        early_data: buffer.split_off(end),
    })
}

fn head_end(buffer: &[u8]) -> Option<usize> {
    buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|position| position + 4)
}

pub fn parse_head(head: &[u8]) -> Result<HostName, RequestError> {
    let text = std::str::from_utf8(head).map_err(|_| RequestError::Malformed)?;
    let line = text.split("\r\n").next().ok_or(RequestError::Malformed)?;
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(RequestError::Malformed);
    };
    if !matches!(version, "HTTP/1.1" | "HTTP/1.0") {
        return Err(RequestError::Malformed);
    }
    if method != "CONNECT" {
        return Err(RequestError::Method);
    }
    let (host, port) = target.rsplit_once(':').ok_or(RequestError::Malformed)?;
    if port != "443" {
        return Err(RequestError::Port);
    }
    HostName::parse(host).map_err(|_| RequestError::Host)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as usize
        }
    }

    #[tokio::test]
    async fn a_connect_request_keeps_the_bytes_after_the_head() {
        let mut input: &[u8] =
            b"CONNECT api.example.com:443 HTTP/1.1\r\nHost: other.example\r\n\r\nhello";
        let connect = read_connect(&mut input).await.expect("request");
        assert_eq!(connect.host.as_str(), "api.example.com");
        assert_eq!(connect.early_data, b"hello");
    }

    #[test]
    fn other_requests_are_refused() {
        for (line, expected) in [
            ("GET http://example.com/ HTTP/1.1", RequestError::Method),
            ("connect example.com:443 HTTP/1.1", RequestError::Method),
            ("CONNECT example.com:80 HTTP/1.1", RequestError::Port),
            ("CONNECT example.com:0443 HTTP/1.1", RequestError::Port),
            ("CONNECT example.com HTTP/1.1", RequestError::Malformed),
            ("CONNECT example.com:443 HTTP/2", RequestError::Malformed),
            ("CONNECT example.com:443", RequestError::Malformed),
            ("CONNECT  example.com:443 HTTP/1.1", RequestError::Malformed),
            ("CONNECT 10.0.0.1:443 HTTP/1.1", RequestError::Host),
            ("CONNECT [::1]:443 HTTP/1.1", RequestError::Host),
            ("CONNECT user@example.com:443 HTTP/1.1", RequestError::Host),
            ("CONNECT localhost:443 HTTP/1.1", RequestError::Host),
            ("", RequestError::Malformed),
        ] {
            assert_eq!(
                parse_head(format!("{line}\r\n\r\n").as_bytes()),
                Err(expected),
                "{line}"
            );
        }
    }

    #[tokio::test]
    async fn long_and_cut_heads_are_refused() {
        let long = vec![b'a'; MAX_HEAD * 2];
        assert_eq!(
            read_connect(&mut long.as_slice()).await,
            Err(RequestError::TooLong)
        );
        assert_eq!(
            read_connect(&mut &b"CONNECT example.com:443 HTTP/1.1\r\n"[..]).await,
            Err(RequestError::Closed)
        );
    }

    #[test]
    fn mutated_heads_never_yield_a_name_outside_the_grammar() {
        let seed = b"CONNECT api.example.com:443 HTTP/1.1\r\nHost: api.example.com\r\n\r\n";
        let mut random = Lcg(7);
        for _ in 0..40_000 {
            let mut head = seed.to_vec();
            for _ in 0..=random.next() % 4 {
                let position = random.next() % head.len();
                match random.next() % 3 {
                    0 => head[position] = random.next() as u8,
                    1 => {
                        head.remove(position);
                    }
                    _ => head.insert(position, random.next() as u8),
                }
            }
            if let Ok(host) = parse_head(&head) {
                assert!(host.as_str().contains('.'));
                assert!(
                    host.as_str()
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b".-".contains(&byte))
                );
            }
        }
    }
}
