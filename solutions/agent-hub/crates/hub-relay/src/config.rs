use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use home_config::{parse_listen, u64_in_range};
use hub_protocol::key::NodeId;
use reqwest::Url;

pub const PUSH_TOKEN: &str = "HUB_RELAY_PUSH_TOKEN";

#[derive(Debug, Parser)]
#[command(name = "hub-relay", version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    Serve(Box<ServeArgs>),
    Healthcheck(HttpArgs),
    #[command(subcommand)]
    Token(TokenCommand),
    #[command(subcommand)]
    Node(NodeCommand),
    #[command(subcommand)]
    Key(KeyCommand),
}

#[derive(Debug, Subcommand)]
pub enum TokenCommand {
    Create(StateArgs),
}

#[derive(Debug, Subcommand)]
pub enum NodeCommand {
    List(StateArgs),
    Remove {
        #[arg(value_parser = NodeId::parse)]
        node: NodeId,
        #[command(flatten)]
        state: StateArgs,
    },
}

#[derive(Debug, Subcommand)]
pub enum KeyCommand {
    Show(KeyArgs),
}

#[derive(Debug, Args)]
pub struct StateArgs {
    #[arg(long, env = "HUB_RELAY_STATE", default_value = "/data/relay.db")]
    pub state: PathBuf,
}

#[derive(Debug, Args)]
pub struct KeyArgs {
    #[arg(long, env = "HUB_RELAY_KEY_FILE")]
    pub key_file: PathBuf,
}

#[derive(Debug, Args)]
pub struct HttpArgs {
    #[arg(long, env = "HUB_RELAY_HTTP_LISTEN", default_value = "0.0.0.0:8080", value_parser = parse_listen)]
    pub http_listen: SocketAddr,
}

#[derive(Debug, Args)]
pub struct ServeArgs {
    #[command(flatten)]
    pub state: StateArgs,
    #[command(flatten)]
    pub key: KeyArgs,
    #[command(flatten)]
    pub http: HttpArgs,
    #[arg(long, env = "HUB_RELAY_NODE_LISTEN", default_value = "0.0.0.0:7443", value_parser = parse_listen)]
    pub node_listen: SocketAddr,
    #[arg(long, env = "HUB_RELAY_CLIENT_LISTEN", default_value = "0.0.0.0:7444", value_parser = parse_listen)]
    pub client_listen: SocketAddr,
    #[arg(long, env = "HUB_RELAY_PUSH_URL")]
    pub push_url: Option<Url>,
    #[arg(long, env = "HUB_RELAY_DRAIN_SECONDS", default_value = "3", value_parser = u64_in_range(0, 60))]
    pub drain_seconds: u64,
    #[arg(long, env = "HUB_RELAY_MAX_NODES", default_value = "64", value_parser = clap::value_parser!(u32).range(1..=1024))]
    pub max_nodes: u32,
    #[arg(long, env = "HUB_RELAY_MAX_STREAMS", default_value = "256", value_parser = clap::value_parser!(u32).range(1..=4096))]
    pub max_streams: u32,
    #[arg(long, env = "HUB_RELAY_MAX_STREAMS_PER_NODE", default_value = "64", value_parser = clap::value_parser!(u32).range(1..=64))]
    pub max_streams_per_node: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_consistent_and_limits_are_bounded() {
        <Cli as clap::CommandFactory>::command().debug_assert();
        let parse = |extra: &[&str]| {
            let base = ["hub-relay", "serve", "--key-file", "/key.pem"];
            Cli::try_parse_from(base.iter().chain(extra))
        };
        assert!(parse(&[]).is_ok());
        for extra in [
            ["--max-nodes", "0"],
            ["--max-streams-per-node", "65"],
            ["--node-listen", "relay:7443"],
            ["--push-url", "not a url"],
        ] {
            assert!(parse(&extra).is_err(), "{extra:?}");
        }
    }
}
