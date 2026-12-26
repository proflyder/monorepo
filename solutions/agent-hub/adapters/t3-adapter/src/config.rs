use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use crate::account::{ADMINISTRATOR, Account};
use crate::t3::Origin;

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
        #[command(flatten)]
        issuer: Issuer,
        #[arg(
            long,
            env = "TARGETS_FILE",
            help = "Allow list, owned by root or by the user of --as-owner"
        )]
        targets: PathBuf,
    },
    #[command(about = "Print the projects of T3 Code as JSON")]
    Projects {
        #[command(flatten)]
        server: Server,
        #[command(flatten)]
        issuer: Issuer,
    },
}

#[derive(Clone, Copy, Debug, Args)]
pub struct Issuer {
    #[cfg(any(target_os = "macos", windows))]
    #[arg(
        long,
        help = "Trust the user of this process where root is expected otherwise"
    )]
    as_owner: bool,
}

impl Issuer {
    pub fn user(self) -> io::Result<Account> {
        #[cfg(any(target_os = "macos", windows))]
        if self.as_owner {
            return crate::account::own_account();
        }
        Ok(ADMINISTRATOR)
    }
}

#[derive(Debug, Args)]
pub struct Server {
    #[arg(long, env = "T3_ORIGIN", help = "Loopback address of T3 Code")]
    pub t3_origin: Origin,
    #[arg(
        long,
        env = "PAIRING_SOCKET",
        help = "Local socket that gives pairing codes"
    )]
    pub pairing_socket: PathBuf,
}

#[derive(Debug, Args)]
pub struct Common {
    #[command(flatten)]
    pub server: Server,
    #[arg(long, env = "GUARD_SOCKET", help = "Local socket of the guard")]
    pub guard_socket: PathBuf,
    #[arg(long, env = "GUARD_UID", help = "User the guard runs as")]
    pub guard_uid: Account,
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

    fn issuer(mode: &str, extra: &[&str]) -> Option<Account> {
        let line = [
            "t3-adapter",
            mode,
            "--t3-origin=http://127.0.0.1:3773",
            "--pairing-socket=/p",
        ];
        let (RunMode::Signals { issuer, .. }
        | RunMode::Tasks { issuer, .. }
        | RunMode::Projects { issuer, .. }) =
            Config::try_parse_from(line.iter().chain(extra)).ok()?.mode;
        issuer.user().ok()
    }

    #[test]
    fn root_is_expected_unless_the_owner_says_otherwise() {
        let owner = cfg!(any(target_os = "macos", windows))
            .then(|| crate::account::own_account().expect("account"));
        let guard = format!("--guard-uid={ADMINISTRATOR}");
        let link = ["--guard-socket=/g", &guard, "--state-dir=/s"];
        let with_targets = [&link[..], &["--targets=/t"]].concat();
        for (mode, options) in [
            ("signals", &link[..]),
            ("tasks", &with_targets),
            ("projects", &[]),
        ] {
            assert_eq!(issuer(mode, options), Some(ADMINISTRATOR), "{mode}");
            let as_owner = [options, &["--as-owner"]].concat();
            assert_eq!(issuer(mode, &as_owner), owner, "{mode}");
        }
        assert_eq!(issuer("tasks", &link), None);
    }
}
