use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use node_release::system::System;

use crate::config::MacConfig;
use crate::services::{Running, Service, Services};

const DEADLINE: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_secs(1);
const SETTLE: Duration = Duration::from_secs(12);
const EXCHANGE: Duration = Duration::from_secs(5);
const REQUEST: &[u8] =
    b"GET /.well-known/t3/environment HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";

pub trait Health {
    fn check(&self, config: &MacConfig) -> anyhow::Result<()>;
}

pub struct ServiceHealth<'a>(pub &'a dyn System);

impl Health for ServiceHealth<'_> {
    fn check(&self, config: &MacConfig) -> anyhow::Result<()> {
        let started = Instant::now();
        while let Err(error) = self.once(config) {
            if started.elapsed() > DEADLINE {
                return Err(error);
            }
            std::thread::sleep(PAUSE);
        }
        let before = self.once(config)?;
        std::thread::sleep(SETTLE);
        ensure!(
            before == self.once(config)?,
            "a service starts again and again: read its log"
        );
        Ok(())
    }
}

impl ServiceHealth<'_> {
    fn once(&self, config: &MacConfig) -> anyhow::Result<Vec<Option<u32>>> {
        let services = Services {
            system: self.0,
            owner: &config.owner,
        };
        let processes = Service::RUNNING
            .into_iter()
            .map(|service| {
                let running = services.describe(service).unwrap_or_default();
                ensure!(
                    running.process.is_some(),
                    "{} does not run{}",
                    service.label(),
                    reason(&running)
                );
                Ok(running.process)
            })
            .collect::<anyhow::Result<_>>()?;
        answers(config.t3_port)?;
        Ok(processes)
    }
}

fn reason(running: &Running) -> String {
    match (&running.signal, &running.last_exit) {
        (Some(signal), _) if signal.starts_with("Killed") => {
            format!(" ({signal}): macOS or a security program stopped it")
        }
        (Some(signal), _) => format!(" ({signal})"),
        (None, Some(code)) => format!(" (last exit code {code})"),
        (None, None) => String::new(),
    }
}

pub fn answers(port: u16) -> anyhow::Result<()> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream =
        TcpStream::connect_timeout(&address, EXCHANGE).context("T3 does not answer")?;
    stream.set_read_timeout(Some(EXCHANGE))?;
    stream.set_write_timeout(Some(EXCHANGE))?;
    stream.write_all(REQUEST)?;
    let mut status = [0_u8; 12];
    stream
        .read_exact(&mut status)
        .context("T3 does not answer")?;
    ensure!(
        status.starts_with(b"HTTP/1.1 200"),
        "another program answers on the port of T3"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn server(answer: &'static [u8]) -> anyhow::Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut request = vec![0; REQUEST.len()];
            stream.read_exact(&mut request).expect("request");
            stream.write_all(answer).expect("answer");
        });
        let result = answers(port);
        server.join().expect("join");
        result
    }

    #[test]
    fn only_a_good_answer_counts() {
        assert!(server(b"HTTP/1.1 200 OK\r\n\r\n").is_ok());
        assert!(server(b"HTTP/1.1 404 Not Found\r\n\r\n").is_err());
        assert!(server(b"").is_err());
    }

    #[test]
    fn a_killed_service_is_explained() {
        let running = Running {
            signal: Some("Killed: 9".to_owned()),
            ..Running::default()
        };
        assert!(reason(&running).contains("security program"));
    }
}
