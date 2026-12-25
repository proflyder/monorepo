use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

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
    },
    #[command(about = "Carry out the task calls of the assistant role")]
    Tasks {
        #[command(flatten)]
        common: Common,
        #[arg(long, env = "TARGETS_FILE", help = "Allow list, owned by root")]
        targets: PathBuf,
    },
}

#[derive(Debug, Args)]
pub struct Common {
    #[arg(long, env = "T3_ORIGIN", help = "Loopback address of T3 Code")]
    pub t3_origin: Origin,
    #[arg(long, env = "T3_PROGRAM", help = "Path of the t3 command")]
    pub t3_program: PathBuf,
    #[arg(long, env = "T3_BASE_DIR", help = "Data folder of T3 Code")]
    pub t3_base_dir: Option<PathBuf>,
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
}
