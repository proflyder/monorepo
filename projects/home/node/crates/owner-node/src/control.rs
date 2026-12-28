use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use node_release::root::Root;
use node_release::system::System as _;

use crate::config::NodeConfig;
use crate::launch::{Part, open_log, own_program, text};
use crate::layout::{CONTROL_SOCKET, GUARD_PROGRAM, GUARD_STATE, installed};
use crate::process::{Local, clean, wait};
use crate::record::{Record, supervisor};
use crate::system::process::{agents, ask_to_end, end_leftovers, force_to_end, start_supervisor};

const HEALTHY_WITHIN: Duration = Duration::from_secs(60);
const SETTLE: Duration = Duration::from_secs(5);
const STOPPED_WITHIN: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_millis(250);
const STARTS_BEFORE_GIVING_UP: u32 = 4;
const EXCHANGE: Duration = Duration::from_secs(5);
const REQUEST: &[u8] =
    b"GET /.well-known/t3/environment HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";

pub trait Control {
    fn is_running(&self) -> anyhow::Result<bool>;
    fn start(&self, config: &NodeConfig) -> anyhow::Result<()>;
    fn stop(&self) -> anyhow::Result<()>;
    fn agents(&self) -> anyhow::Result<usize>;
    fn take_token(&self, token: &str) -> anyhow::Result<()>;

    fn leave_the_system(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

pub struct Background<'a>(pub &'a Root);

impl Control for Background<'_> {
    fn is_running(&self) -> anyhow::Result<bool> {
        Ok(supervisor(self.0)?.is_some())
    }

    fn start(&self, config: &NodeConfig) -> anyhow::Result<()> {
        self.end_leftovers()?;
        let log = open_log(self.0, "supervisor")?;
        let mut child = start_supervisor(
            own_program(self.0, "supervise")?
                .command()
                .stdout(log.try_clone()?)
                .stderr(log),
        )?;
        let started = self.healthy(config, Some(&mut child));
        Self::or_stop(started, || self.stop())
    }

    fn stop(&self) -> anyhow::Result<()> {
        if let Some(process) = supervisor(self.0)? {
            let asked = ask_to_end(self.0, process);
            if asked.is_err() || !self.gone_within(STOPPED_WITHIN)? {
                force_to_end(&Record::load(self.0)?, process)?;
                ensure!(
                    self.gone_within(STOPPED_WITHIN)?,
                    "process {process} does not end"
                );
            }
        }
        self.end_leftovers()
    }

    fn agents(&self) -> anyhow::Result<usize> {
        if !self.is_running()? {
            return Ok(0);
        }
        agents(self.0)
    }

    fn take_token(&self, token: &str) -> anyhow::Result<()> {
        let state = text(self.0, GUARD_STATE);
        let mut guard = clean(
            installed(self.0, GUARD_PROGRAM)?,
            &["join", "--state-dir", &state],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot start the guard")?;
        let mut input = guard.stdin.take().context("the guard has no input")?;
        let written = input.write_all(token.as_bytes());
        drop(input);
        let output = guard.wait_with_output()?;
        ensure!(
            output.status.success(),
            "the guard did not take the token: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        written.context("the guard did not read the token")
    }
}

impl Background<'_> {
    pub(crate) fn or_stop(
        started: anyhow::Result<()>,
        stop: impl FnOnce() -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let Err(error) = started else {
            return Ok(());
        };
        stop().with_context(|| format!("a part failed ({error:#}) and the rest did not stop"))?;
        Err(error.context("everything is stopped again"))
    }

    fn end_leftovers(&self) -> anyhow::Result<()> {
        let record = Record::load(self.0)?;
        if record != Record::default() {
            wait(end_leftovers(self.0, record.family))?;
            Record::default().save(self.0)?;
        }
        Ok(())
    }

    fn gone_within(&self, limit: Duration) -> anyhow::Result<bool> {
        let started = Instant::now();
        while self.is_running()? {
            if started.elapsed() > limit {
                return Ok(false);
            }
            std::thread::sleep(PAUSE);
        }
        Ok(true)
    }

    pub(crate) fn healthy(
        &self,
        config: &NodeConfig,
        mut child: Option<&mut Child>,
    ) -> anyhow::Result<()> {
        let started = Instant::now();
        while let Err(error) = self.once(config) {
            let ended = match &mut child {
                Some(child) => child.try_wait()?,
                None => None,
            };
            if let Some(status) = ended {
                #[cfg(windows)]
                ensure!(
                    !crate::system::supervision::was_refused(status),
                    crate::system::supervision::KEPT_BY_TERMINAL
                );
                ensure!(status.success(), "the supervisor ended with {status}");
            }
            if started.elapsed() > HEALTHY_WITHIN || self.gives_up()? {
                return Err(error);
            }
            std::thread::sleep(PAUSE);
        }
        let before = self.once(config)?;
        std::thread::sleep(SETTLE);
        ensure!(
            before == self.once(config)?,
            "a part starts again and again: read its log"
        );
        Ok(())
    }

    fn gives_up(&self) -> anyhow::Result<bool> {
        let record = Record::load(self.0)?;
        Ok(record
            .parts
            .iter()
            .filter(|(part, _)| Part::ALWAYS.contains(part))
            .any(|(_, part)| part.process.is_none() && part.starts >= STARTS_BEFORE_GIVING_UP))
    }

    fn once(&self, config: &NodeConfig) -> anyhow::Result<Record> {
        let mut record = Record::load(self.0)?;
        record.parts.retain(|part, _| Part::ALWAYS.contains(part));
        ensure!(
            self.is_running()? && !record.parts.is_empty(),
            "the supervisor does not run: read logs/supervisor.log"
        );
        for (part, state) in &record.parts {
            if state.process.is_none() {
                bail!(
                    "{} does not run: {}",
                    part.name(),
                    state.last_end.as_deref().unwrap_or("it did not start")
                );
            }
        }
        answers(config.t3_port)?;
        guard_answers(self.0)?;
        Ok(Record {
            family: Vec::new(),
            ..record
        })
    }
}

pub fn guard_answers(root: &Root) -> anyhow::Result<String> {
    Local
        .run(
            &installed(root, GUARD_PROGRAM)?.display().to_string(),
            &["status", "--control-socket", &text(root, CONTROL_SOCKET)],
        )
        .context("the guard does not answer")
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
}
