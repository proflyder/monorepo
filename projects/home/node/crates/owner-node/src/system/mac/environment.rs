use std::path::{Path, PathBuf};

use node_release::root::Root;

use super::layout::SHELL;
use crate::config::NodeConfig;
use crate::environment::Variables;
use crate::launch::text;
use crate::layout::{T3_HOME, TEMPORARY};

pub const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
pub const SEPARATOR: &str = ":";

#[must_use]
pub fn system_path() -> String {
    SYSTEM_PATH.to_owned()
}

#[must_use]
pub fn neutral_folder() -> PathBuf {
    PathBuf::from("/")
}

#[must_use]
pub fn personal(root: &Root, config: &NodeConfig) -> Variables {
    vec![
        ("HOME", config.owner.home.display().to_string()),
        ("USER", config.owner.name.clone()),
        ("LOGNAME", config.owner.name.clone()),
        ("LANG", "en_US.UTF-8".to_owned()),
        ("TMPDIR", text(root, TEMPORARY)),
    ]
}

#[must_use]
pub fn shell(root: &Root) -> Variables {
    vec![
        ("SHELL", text(root, SHELL)),
        ("T3CODE_TERMINAL_SHELL", "/bin/zsh".to_owned()),
    ]
}

#[must_use]
pub fn of_an_agent(home: &Path) -> Variables {
    vec![("HOME", home.display().to_string())]
}

#[must_use]
pub fn marker(root: &Root) -> String {
    format!("T3CODE_HOME={}", text(root, T3_HOME))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use node_release::root::Root;

    use crate::config::tests::example;
    use crate::environment::t3;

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
                "T3CODE_ENVIRONMENT_LABEL",
                "T3CODE_HOME",
                "T3CODE_NO_BROWSER",
                "T3CODE_TELEMETRY_ENABLED",
                "SHELL",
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
