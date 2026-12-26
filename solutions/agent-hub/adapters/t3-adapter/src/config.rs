use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use crate::t3::Origin;

pub const ROOT: u32 = 0;

#[derive(Debug, Parser)]
#[command(version, about = "Connects the hub guard with T3 Code")]
pub struct Config {
    #[command(subcommand)]
    pub mode: RunMode,
}

#[derive(Debug, Subcommand)]
pub enum RunMode {
    #[command(about = "Report finished work and pending questions as signals without content")]
    Signals {
        #[command(flatten)]
        common: Common,
        #[command(flatten)]
        issuer: Issuer,
    },
    #[command(about = "Carry out the task calls of the assistant role")]
    Tasks {
        #[command(flatten)]
        common: Common,
        #[arg(long, env = "TARGETS_FILE", help = "Allow list, owned by root")]
        targets: PathBuf,
    },
}

#[derive(Clone, Copy, Debug, Args)]
pub struct Issuer {
    #[cfg(target_os = "macos")]
    #[arg(
        long,
        help = "Take pairing codes from the user of this process, not from root"
    )]
    as_owner: bool,
}

impl Issuer {
    #[must_use]
    pub fn user(self) -> u32 {
        #[cfg(target_os = "macos")]
        if self.as_owner {
            return rustix::process::geteuid().as_raw();
        }
        ROOT
    }
}

#[derive(Debug, Args)]
pub struct Common {
    #[arg(long, env = "T3_ORIGIN", help = "Loopback address of T3 Code")]
    pub t3_origin: Origin,
    #[arg(
        long,
        env = "PAIRING_SOCKET",
        help = "Unix socket that gives pairing codes"
    )]
    pub pairing_socket: PathBuf,
    #[arg(long, env = "GUARD_SOCKET", help = "Unix socket of the guard")]
    pub guard_socket: PathBuf,
    #[arg(long, env = "GUARD_UID", help = "User the guard runs as")]
    pub guard_uid: u32,
    #[arg(long, env = "STATE_DIR", help = "Private folder of this mode")]
    pub state_dir: PathBuf,
    #[arg(long, env = "METRICS_ADDR", help = "Loopback address for metrics")]
    pub metrics_addr: Option<SocketAddr>,
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;

    use super::*;

    #[test]
    fn the_command_line_is_consistent() {
        Config::command().debug_assert();
    }

    fn issuer(mode: &str, extra: &[&str]) -> Option<u32> {
        let line = [
            "t3-adapter",
            mode,
            "--t3-origin=http://127.0.0.1:3773",
            "--pairing-socket=/p",
            "--guard-socket=/g",
            "--guard-uid=7",
            "--state-dir=/s",
        ];
        match Config::try_parse_from(line.iter().chain(extra)).ok()?.mode {
            RunMode::Signals { issuer, .. } => Some(issuer.user()),
            RunMode::Tasks { .. } => Some(ROOT),
        }
    }

    #[test]
    fn codes_come_from_root_unless_a_mac_owner_says_otherwise() {
        assert_eq!(issuer("signals", &[]), Some(ROOT));
        assert_eq!(issuer("tasks", &["--targets=/t"]), Some(ROOT));
        assert_eq!(issuer("tasks", &["--targets=/t", "--as-owner"]), None);
        let owner = cfg!(target_os = "macos").then(|| rustix::process::geteuid().as_raw());
        assert_eq!(issuer("signals", &["--as-owner"]), owner);
    }
}
