use std::path::{Path, PathBuf};

use node_release::root::Root;

use crate::config::NodeConfig;
use crate::environment::Variables;
use crate::launch::text;
use crate::layout::TEMPORARY;

pub const SEPARATOR: &str = ";";
pub const KEPT: &[&str] = &[
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATHEXT",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "USERNAME",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "CommonProgramFiles",
    "CommonProgramFiles(x86)",
    "CommonProgramW6432",
];
const NEEDED_BY_AGENTS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "OPENAI_API_KEY",
    "OPENAI_BASE_URL",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NODE_EXTRA_CA_CERTS",
];
const SYSTEM_FOLDERS: &[&str] = &["", r"System32\Wbem", r"System32\WindowsPowerShell\v1.0"];

fn system_root() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
}

#[must_use]
pub fn system_path() -> String {
    let root = system_root();
    std::iter::once(neutral_folder())
        .chain(SYSTEM_FOLDERS.iter().map(|folder| root.join(folder)))
        .map(|folder| folder.display().to_string())
        .collect::<Vec<_>>()
        .join(SEPARATOR)
}

#[must_use]
pub fn neutral_folder() -> PathBuf {
    system_root().join("System32")
}

#[must_use]
pub fn personal(root: &Root, config: &NodeConfig) -> Variables {
    vec![
        ("USERPROFILE", config.owner.home.display().to_string()),
        ("TEMP", text(root, TEMPORARY)),
        ("TMP", text(root, TEMPORARY)),
    ]
}

#[must_use]
pub const fn shell(_: &Root) -> Variables {
    Variables::new()
}

#[must_use]
pub fn of_an_agent(home: &Path) -> Variables {
    vec![("USERPROFILE", home.display().to_string())]
}

#[must_use]
pub fn unseen(is_set: impl Fn(&str) -> bool) -> Vec<&'static str> {
    NEEDED_BY_AGENTS
        .iter()
        .copied()
        .filter(|name| is_set(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variable_an_agent_would_miss_is_named() {
        assert_eq!(unseen(|name| name == "CODEX_HOME"), ["CODEX_HOME"]);
        for name in unseen(|_| true) {
            assert!(!KEPT.contains(&name), "{name}");
        }
    }
}
