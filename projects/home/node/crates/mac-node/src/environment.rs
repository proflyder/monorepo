use std::path::PathBuf;

use crate::config::MacConfig;
use crate::layout::{ADAPTER_STATE, PAIRING_SOCKET, SHELL, SIGNALS_SOCKET, SYSTEM_PATH, T3_HOME};

pub type Variables = Vec<(&'static str, String)>;

fn personal(config: &MacConfig, temporary: &str) -> Variables {
    vec![
        ("HOME", config.owner.home.display().to_string()),
        ("USER", config.owner.name.clone()),
        ("LOGNAME", config.owner.name.clone()),
        ("LANG", "en_US.UTF-8".to_owned()),
        ("TMPDIR", temporary.to_owned()),
    ]
}

#[must_use]
pub fn search_path(folders: &[PathBuf]) -> String {
    folders
        .iter()
        .map(|folder| folder.display().to_string())
        .chain([SYSTEM_PATH.to_owned()])
        .collect::<Vec<_>>()
        .join(":")
}

#[must_use]
pub fn t3(config: &MacConfig, temporary: &str) -> Variables {
    let mut variables = personal(config, temporary);
    variables.extend([
        ("PATH", search_path(&config.path)),
        ("SHELL", SHELL.to_owned()),
        ("T3CODE_ENVIRONMENT_LABEL", config.node.clone()),
        ("T3CODE_HOME", T3_HOME.to_owned()),
        ("T3CODE_NO_BROWSER", "true".to_owned()),
        ("T3CODE_TELEMETRY_ENABLED", "false".to_owned()),
        ("T3CODE_TERMINAL_SHELL", "/bin/zsh".to_owned()),
    ]);
    variables
}

#[must_use]
pub fn pairing(config: &MacConfig, temporary: &str) -> Variables {
    let mut variables = personal(config, temporary);
    variables.extend([
        ("PATH", SYSTEM_PATH.to_owned()),
        ("T3CODE_HOME", T3_HOME.to_owned()),
        ("T3CODE_TELEMETRY_ENABLED", "false".to_owned()),
    ]);
    variables
}

#[must_use]
pub fn adapter(config: &MacConfig, guard: u32) -> Variables {
    vec![
        ("PATH", SYSTEM_PATH.to_owned()),
        ("T3_ORIGIN", format!("http://{}", config.origin())),
        ("PAIRING_SOCKET", PAIRING_SOCKET.to_owned()),
        ("GUARD_SOCKET", SIGNALS_SOCKET.to_owned()),
        ("GUARD_UID", guard.to_string()),
        ("STATE_DIR", ADAPTER_STATE.to_owned()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::example;

    #[test]
    fn t3_gets_a_fixed_list_of_variables() {
        let variables = t3(&example(), "/tmp/t");
        let names: Vec<_> = variables.iter().map(|&(name, _)| name).collect();
        assert_eq!(
            names,
            [
                "HOME",
                "USER",
                "LOGNAME",
                "LANG",
                "TMPDIR",
                "PATH",
                "SHELL",
                "T3CODE_ENVIRONMENT_LABEL",
                "T3CODE_HOME",
                "T3CODE_NO_BROWSER",
                "T3CODE_TELEMETRY_ENABLED",
                "T3CODE_TERMINAL_SHELL",
            ]
        );
        let path = &variables[5].1;
        assert_eq!(
            path,
            "/Users/owner/.local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
        );
    }
}
