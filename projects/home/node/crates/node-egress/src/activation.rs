use std::env;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};

const FIRST_DESCRIPTOR: i32 = 3;

pub fn single_socket() -> io::Result<OwnedFd> {
    check(
        env::var("LISTEN_PID").ok().as_deref(),
        env::var("LISTEN_FDS").ok().as_deref(),
        std::process::id(),
    )?;
    // SAFETY: systemd passed exactly one open descriptor to this process and nothing else takes it.
    Ok(unsafe { OwnedFd::from_raw_fd(FIRST_DESCRIPTOR) })
}

fn check(pid: Option<&str>, count: Option<&str>, own_pid: u32) -> io::Result<()> {
    let for_us = pid.and_then(|pid| pid.parse().ok()) == Some(own_pid);
    if for_us && count == Some("1") {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "expected exactly one socket from systemd",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_socket_for_this_process_is_accepted() {
        assert!(check(Some("7"), Some("1"), 7).is_ok());
        for (pid, count) in [
            (None, None),
            (Some("7"), None),
            (None, Some("1")),
            (Some("8"), Some("1")),
            (Some("7"), Some("0")),
            (Some("7"), Some("2")),
            (Some("x"), Some("1")),
        ] {
            assert!(check(pid, count, 7).is_err());
        }
    }
}
