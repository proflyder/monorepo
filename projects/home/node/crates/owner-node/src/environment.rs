use std::path::PathBuf;

use node_release::root::Root;

use crate::config::NodeConfig;
use crate::launch::text;
use crate::layout::{ADAPTER_STATE, PAIRING_SOCKET, SIGNALS_SOCKET, T3_HOME};
use crate::process::own_account;
use crate::system::environment::{SEPARATOR, personal, shell};

pub use crate::system::environment::{neutral_folder, of_an_agent, system_path};

pub type Variables = Vec<(&'static str, String)>;

#[must_use]
pub fn search_path(folders: &[PathBuf]) -> String {
    folders
        .iter()
        .map(|folder| folder.display().to_string())
        .chain([system_path()])
        .collect::<Vec<_>>()
        .join(SEPARATOR)
}

#[must_use]
pub fn t3(root: &Root, config: &NodeConfig) -> Variables {
    let mut variables = personal(root, config);
    variables.extend([
        ("PATH", search_path(&config.path)),
        ("T3CODE_ENVIRONMENT_LABEL", config.node.clone()),
        ("T3CODE_HOME", text(root, T3_HOME)),
        ("T3CODE_NO_BROWSER", "true".to_owned()),
        ("T3CODE_TELEMETRY_ENABLED", "false".to_owned()),
    ]);
    variables.extend(shell(root));
    variables
}

#[must_use]
pub fn pairing(root: &Root, config: &NodeConfig) -> Variables {
    let mut variables = personal(root, config);
    variables.extend([
        ("PATH", system_path()),
        ("T3CODE_HOME", text(root, T3_HOME)),
        ("T3CODE_TELEMETRY_ENABLED", "false".to_owned()),
    ]);
    variables
}

pub fn adapter(root: &Root, config: &NodeConfig) -> anyhow::Result<Variables> {
    Ok(vec![
        ("PATH", system_path()),
        ("T3_ORIGIN", format!("http://{}", config.origin())),
        ("PAIRING_SOCKET", text(root, PAIRING_SOCKET)),
        ("GUARD_SOCKET", text(root, SIGNALS_SOCKET)),
        ("GUARD_UID", own_account()?),
        ("STATE_DIR", text(root, ADAPTER_STATE)),
    ])
}
