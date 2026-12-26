use anyhow::Context;

use crate::instance::Instance;
use crate::layout::UNITS;
use node_release::root::Root;

const LOOKUP_IN_THE_UNIT: &str = "/usr/bin/env";
const OWN_TO_THE_SERVICE: &[&str] = &["Type", "ExecStart", "Restart", "RestartSec", "LogNamespace"];

pub fn arguments(
    root: &Root,
    instance: Instance,
    interactive: bool,
    command: &[String],
) -> anyhow::Result<Vec<String>> {
    let path = root.path(&format!("{UNITS}/{}", instance.t3_service()));
    let unit = std::fs::read_to_string(&path)
        .with_context(|| format!("cannot read {}", path.display()))?;
    let mut arguments = vec![
        "--quiet".to_owned(),
        "--collect".to_owned(),
        "--wait".to_owned(),
        if interactive { "--pty" } else { "--pipe" }.to_owned(),
    ];
    arguments.extend(
        service_lines(&unit)
            .filter(|line| {
                line.split_once('=')
                    .is_some_and(|(key, _)| !OWN_TO_THE_SERVICE.contains(&key))
            })
            .map(|line| format!("--property={line}")),
    );
    arguments.extend(["--", LOOKUP_IN_THE_UNIT, "--"].map(str::to_owned));
    arguments.extend_from_slice(command);
    Ok(arguments)
}

fn service_lines(unit: &str) -> impl Iterator<Item = &str> {
    unit.lines()
        .skip_while(|line| *line != "[Service]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::text;

    #[test]
    fn a_command_gets_every_restriction_of_the_app() {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        std::fs::create_dir_all(root.path(UNITS)).expect("create");
        let path = format!("{UNITS}/node-t3-owner.service");
        let unit = text(&path);
        std::fs::write(root.path(&path), &unit).expect("write");
        let command = ["codex".to_owned(), "--version".to_owned()];
        let arguments = arguments(&root, Instance::Owner, false, &command).expect("arguments");
        for line in service_lines(&unit).filter(|line| !line.is_empty()) {
            let own = OWN_TO_THE_SERVICE
                .iter()
                .any(|key| line.starts_with(&format!("{key}=")));
            assert_eq!(
                !own,
                arguments.contains(&format!("--property={line}")),
                "{line}"
            );
        }
        assert!(arguments.contains(&"--property=User=node-agent".to_owned()));
        let started = ["--", "/usr/bin/env", "--", "codex", "--version"];
        assert_eq!(arguments[arguments.len() - started.len()..], started);
    }

    #[test]
    fn a_missing_unit_is_an_error() {
        let directory = tempfile::tempdir().expect("directory");
        assert!(arguments(&Root::at(directory.path()), Instance::Owner, false, &[]).is_err());
    }
}
