use std::path::PathBuf;

use node_release::root::Root;

use crate::config::NodeConfig;
use crate::launch::text;
use crate::layout::{
    ADAPTER_STATE, PAIRING_SOCKET, SHELL, SIGNALS_SOCKET, SYSTEM_PATH, T3_HOME, TEMPORARY,
};

pub type Variables = Vec<(&'static str, String)>;

fn personal(root: &Root, config: &NodeConfig) -> Variables {
    vec![
        ("HOME", config.owner.home.display().to_string()),
        ("USER", config.owner.name.clone()),
        ("LOGNAME", config.owner.name.clone()),
        ("LANG", "en_US.UTF-8".to_owned()),
        ("TMPDIR", text(root, TEMPORARY)),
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
pub fn marker(root: &Root) -> String {
    format!("T3CODE_HOME={}", text(root, T3_HOME))
}

#[must_use]
pub fn t3(root: &Root, config: &NodeConfig) -> Variables {
    let mut variables = personal(root, config);
    variables.extend([
        ("PATH", search_path(&config.path)),
        ("SHELL", text(root, SHELL)),
        ("T3CODE_ENVIRONMENT_LABEL", config.node.clone()),
        ("T3CODE_HOME", text(root, T3_HOME)),
        ("T3CODE_NO_BROWSER", "true".to_owned()),
        ("T3CODE_TELEMETRY_ENABLED", "false".to_owned()),
        ("T3CODE_TERMINAL_SHELL", "/bin/zsh".to_owned()),
    ]);
    variables
}

#[must_use]
pub fn pairing(root: &Root, config: &NodeConfig) -> Variables {
    let mut variables = personal(root, config);
    variables.extend([
        ("PATH", SYSTEM_PATH.to_owned()),
        ("T3CODE_HOME", text(root, T3_HOME)),
        ("T3CODE_TELEMETRY_ENABLED", "false".to_owned()),
    ]);
    variables
}

#[must_use]
pub fn adapter(root: &Root, config: &NodeConfig) -> Variables {
    vec![
        ("PATH", SYSTEM_PATH.to_owned()),
        ("T3_ORIGIN", format!("http://{}", config.origin())),
        ("PAIRING_SOCKET", text(root, PAIRING_SOCKET)),
        ("GUARD_SOCKET", text(root, SIGNALS_SOCKET)),
        ("GUARD_UID", rustix::process::geteuid().as_raw().to_string()),
        ("STATE_DIR", text(root, ADAPTER_STATE)),
    ]
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::config::tests::example;

    #[test]
    fn t3_gets_a_fixed_list_of_variables() {
        let variables = t3(&Root::at(Path::new("/base")), &example());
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
