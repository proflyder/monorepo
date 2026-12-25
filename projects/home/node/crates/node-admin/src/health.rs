use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};

use crate::instance::Instance;
use crate::layout::Root;
use crate::system::System;

const DEADLINE: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_secs(1);
const SETTLE: Duration = Duration::from_secs(5);
const REQUEST: &[u8] =
    b"GET /.well-known/t3/environment HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
const EXCHANGE: Duration = Duration::from_secs(5);

pub trait Health {
    fn check(&self, instances: &[Instance]) -> anyhow::Result<()>;
}

pub struct ServiceHealth<'a> {
    pub root: &'a Root,
    pub system: &'a dyn System,
}

impl Health for ServiceHealth<'_> {
    fn check(&self, instances: &[Instance]) -> anyhow::Result<()> {
        let started = Instant::now();
        while let Err(error) = self.once(instances) {
            if started.elapsed() > DEADLINE {
                return Err(error);
            }
            std::thread::sleep(PAUSE);
        }
        let before = self.restarts(instances)?;
        std::thread::sleep(SETTLE);
        self.once(instances)?;
        ensure!(
            before == self.restarts(instances)?,
            "a service restarts again and again"
        );
        Ok(())
    }
}

impl ServiceHealth<'_> {
    fn once(&self, instances: &[Instance]) -> anyhow::Result<()> {
        for unit in units(instances) {
            self.system
                .run("systemctl", &["is-active", "--quiet", &unit])
                .with_context(|| format!("{unit} is not active"))?;
        }
        for instance in instances {
            answers(&self.root.path(&instance.door()))
                .with_context(|| format!("T3 of {instance} does not answer"))?;
        }
        Ok(())
    }

    fn restarts(&self, instances: &[Instance]) -> anyhow::Result<Vec<String>> {
        units(instances)
            .iter()
            .filter(|unit| unit.ends_with(".service"))
            .map(|unit| {
                Ok(self.system.run(
                    "systemctl",
                    &["show", "--property=NRestarts", "--value", unit],
                )?)
            })
            .collect()
    }
}

fn units(instances: &[Instance]) -> Vec<String> {
    let mut units = vec![
        "node-firewall.service".to_owned(),
        "node-guard.service".to_owned(),
    ];
    for instance in instances {
        units.push(instance.t3_service());
        units.push(format!("node-egress-{instance}.socket"));
        units.push(format!("node-door-{instance}.socket"));
        units.push(format!("node-pairing-{instance}.socket"));
        units.push(format!("node-adapter-{instance}.service"));
    }
    units
}

pub fn answers(socket: &Path) -> anyhow::Result<()> {
    let mut stream = UnixStream::connect(socket).context("cannot open the door")?;
    stream.set_read_timeout(Some(EXCHANGE))?;
    stream.set_write_timeout(Some(EXCHANGE))?;
    stream.write_all(REQUEST)?;
    let mut status = [0_u8; 12];
    stream.read_exact(&mut status)?;
    if !status.starts_with(b"HTTP/1.1 200") {
        bail!("unexpected answer");
    }
    Ok(())
}

pub struct Drill<'a> {
    inner: &'a dyn Health,
    pending: std::cell::Cell<bool>,
}

impl<'a> Drill<'a> {
    #[must_use]
    pub const fn new(inner: &'a dyn Health) -> Self {
        Self {
            inner,
            pending: std::cell::Cell::new(true),
        }
    }
}

impl Health for Drill<'_> {
    fn check(&self, instances: &[Instance]) -> anyhow::Result<()> {
        self.inner.check(instances)?;
        ensure!(
            !self.pending.replace(false),
            "drill: a failure was requested"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;

    use super::*;

    fn door(answer: &'static [u8]) -> anyhow::Result<()> {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("door");
        let listener = UnixListener::bind(&path).expect("bind");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut request = vec![0; REQUEST.len()];
            stream.read_exact(&mut request).expect("request");
            stream.write_all(answer).expect("answer");
        });
        let result = answers(&path);
        server.join().expect("join");
        result
    }

    #[test]
    fn only_a_good_answer_counts() {
        assert!(door(b"HTTP/1.1 200 OK\r\n\r\n").is_ok());
        assert!(door(b"HTTP/1.1 503 Service Unavailable\r\n\r\n").is_err());
        assert!(door(b"").is_err());
        assert!(answers(Path::new("/nonexistent/door")).is_err());
    }

    #[test]
    fn a_drill_fails_once() {
        struct Healthy;
        impl Health for Healthy {
            fn check(&self, _: &[Instance]) -> anyhow::Result<()> {
                Ok(())
            }
        }
        let drill = Drill::new(&Healthy);
        assert!(drill.check(&[]).is_err());
        assert!(drill.check(&[]).is_ok());
    }
}
