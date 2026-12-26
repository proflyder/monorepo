use std::collections::BTreeMap;
use std::net::SocketAddrV4;
use std::path::PathBuf;

use node_release::agent::Agent;
use node_release::connection::AndroidApp;
use serde::Deserialize;

use crate::config::{NodeConfig, Owner};
use crate::discovery::{find, folders, version};
use crate::process::owner_name;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relay {
    pub relay_address: SocketAddrV4,
    pub relay_key: String,
    pub client_relay_address: String,
    pub android_app: Option<AndroidApp>,
}

pub struct Draft {
    pub node: String,
    pub relay: Relay,
    pub home: PathBuf,
    pub caller_path: Option<String>,
    pub agents: BTreeMap<Agent, PathBuf>,
    pub t3_port: u16,
}

impl Draft {
    pub fn config(self) -> anyhow::Result<NodeConfig> {
        let folders = folders(&self.home, self.caller_path.as_deref());
        let found = find(&folders, self.agents)?;
        for (agent, program) in &found.agents {
            let version = version(program, &self.home, &found.path)
                .unwrap_or_else(|error| format!("does not start: {error}"));
            eprintln!("{agent}: {} ({version})", program.display());
        }
        for agent in Agent::ALL {
            if !found.agents.contains_key(&agent) {
                eprintln!("{agent}: not found, T3 will not offer it");
            }
        }
        let config = NodeConfig {
            node: self.node,
            owner: Owner {
                name: owner_name()?,
                home: self.home,
            },
            agents: found.agents,
            path: found.path,
            t3_port: self.t3_port,
            relay_address: self.relay.relay_address,
            relay_key: self.relay.relay_key,
            client_relay_address: self.relay.client_relay_address,
            android_app: self.relay.android_app,
        };
        config.check()?;
        Ok(config)
    }
}
