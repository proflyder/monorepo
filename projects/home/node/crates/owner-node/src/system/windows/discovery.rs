use std::path::{Path, PathBuf};

use super::environment::SEPARATOR;

const HOME_FOLDERS: &[&str] = &[r".local\bin", r"AppData\Roaming\npm"];
const TEMPORARY: &str = r"AppData\Local\Temp";
const SHIM: &str = "cmd";
const KINDS: [&str; 2] = ["exe", SHIM];

#[must_use]
pub fn folders(home: &Path, caller: Option<&str>) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = HOME_FOLDERS
        .iter()
        .map(|folder| home.join(folder))
        .collect();
    let named = caller.unwrap_or_default().split(SEPARATOR);
    for folder in named.map(|folder| PathBuf::from(folder.trim_end_matches('\\'))) {
        let lasting = folder.is_absolute() && !folder.starts_with(home.join(TEMPORARY));
        if lasting && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

pub fn file_names(name: &str) -> impl Iterator<Item = String> {
    KINDS.into_iter().map(move |kind| format!("{name}.{kind}"))
}

#[must_use]
pub fn is_program(path: &Path) -> bool {
    path.is_file() && KINDS.iter().any(|kind| is_of(path, kind))
}

fn is_of(path: &Path, kind: &str) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(kind))
}

pub fn interpreter(program: &Path) -> anyhow::Result<Option<String>> {
    Ok(is_of(program, SHIM).then(|| "node".to_owned()))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use node_release::agent::Agent;

    use super::*;
    use crate::discovery::{Found, find, version};

    fn program(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create");
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn a_shim_brings_the_folder_of_node_along() {
        let directory = tempfile::tempdir().expect("directory");
        let folders = ["a", "b", "c"].map(|name| directory.path().join(name));
        program(&folders[0].join("codex"), "shell");
        program(&folders[0].join("codex.cmd"), "shim");
        program(&folders[1].join("claude.exe"), "program");
        program(&folders[2].join("node.exe"), "program");
        let found = find(&folders, BTreeMap::new()).expect("find");
        assert_eq!(
            found,
            Found {
                agents: BTreeMap::from([
                    (Agent::Claude, folders[1].join("claude.exe")),
                    (Agent::Codex, folders[0].join("codex.cmd")),
                ]),
                path: vec![folders[1].clone(), folders[0].clone(), folders[2].clone()],
            }
        );
    }

    #[test]
    fn a_shim_in_a_folder_with_a_space_answers() {
        let directory = tempfile::tempdir().expect("directory");
        let own = directory.path().join("own programs").join("claude.cmd");
        program(&own, "@echo off\r\necho 1.2.3 %1\r\n");
        let version = version(&own, directory.path(), &[]).expect("version");
        assert_eq!(version, "1.2.3 --version");
    }

    #[test]
    fn folders_of_a_terminal_session_are_not_taken() {
        let caller = r"C:\Users\owner\AppData\Local\Temp\x;relative;C:\Program Files\nodejs\;C:\Users\owner\.local\bin";
        assert_eq!(
            folders(Path::new(r"C:\Users\owner"), Some(caller)),
            [
                r"C:\Users\owner\.local\bin",
                r"C:\Users\owner\AppData\Roaming\npm",
                r"C:\Program Files\nodejs",
            ]
            .map(PathBuf::from)
        );
    }
}
