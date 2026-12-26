use std::path::Path;

use node_release::agent::Agent;
use serde::{Deserialize, Serialize};

pub use crate::system::process::{
    Local, clean, find, hand_over, own_account, owner_name, refuse_administrator,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Process {
    pub id: u32,
    pub started: String,
}

#[must_use]
pub fn is_agent(program: &Path) -> bool {
    program.file_stem().is_some_and(|name| {
        Agent::ALL
            .iter()
            .any(|agent| name.eq_ignore_ascii_case(agent.name()))
    })
}

pub fn wait<T>(work: impl Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(work)
}
