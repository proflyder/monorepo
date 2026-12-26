use std::path::Path;

use anyhow::Context;

use crate::instance::Instance;
use node_release::agent::Agent;
use node_release::root::Root;
use node_release::system::System;

pub trait Agents {
    fn running(&self, instances: &[Instance]) -> anyhow::Result<usize>;
}

pub struct ProcessAgents<'a> {
    pub root: &'a Root,
    pub system: &'a dyn System,
}

impl Agents for ProcessAgents<'_> {
    fn running(&self, instances: &[Instance]) -> anyhow::Result<usize> {
        let mut count = 0;
        for instance in instances {
            let group = self.system.run(
                "systemctl",
                &[
                    "show",
                    "--property=ControlGroup",
                    "--value",
                    &instance.t3_service(),
                ],
            )?;
            let group = group.trim();
            if !group.is_empty() {
                count += self.count(&self.root.path(&format!("/sys/fs/cgroup{group}")))?;
            }
        }
        Ok(count)
    }
}

impl ProcessAgents<'_> {
    fn count(&self, group: &Path) -> anyhow::Result<usize> {
        let processes = match std::fs::read_to_string(group.join("cgroup.procs")) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error).context("cannot list the processes of the app"),
        };
        let mut count = processes
            .lines()
            .filter(|process| self.is_agent(process))
            .count();
        for entry in std::fs::read_dir(group)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                count += self.count(&entry.path())?;
            }
        }
        Ok(count)
    }

    fn is_agent(&self, process: &str) -> bool {
        std::fs::read_link(self.root.path(&format!("/proc/{process}/exe")))
            .ok()
            .and_then(|path| path.file_name()?.to_str().map(str::to_owned))
            .is_some_and(|name| Agent::ALL.iter().any(|agent| agent.name() == name))
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use node_release::system::CommandError;

    struct OneGroup;

    impl System for OneGroup {
        fn run(&self, _: &str, _: &[&str]) -> Result<String, CommandError> {
            Ok("/system.slice/node-t3-owner.service\n".to_owned())
        }

        fn own(&self, _: &Path, _: u32, _: u32) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn agents_are_counted_in_nested_groups() {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        let group = root.path("/sys/fs/cgroup/system.slice/node-t3-owner.service");
        std::fs::create_dir_all(group.join("inner")).expect("create");
        std::fs::write(group.join("cgroup.procs"), "10\n11\n12\n").expect("write");
        std::fs::write(group.join("inner/cgroup.procs"), "13\n").expect("write");
        for (process, program) in [
            (10, "/opt/node/versions/0.1.0/t3/t3"),
            (11, "/opt/node/versions/0.1.0/bin/claude"),
            (13, "/opt/node/versions/0.1.0/bin/codex"),
        ] {
            let path = root.path(&format!("/proc/{process}"));
            std::fs::create_dir_all(&path).expect("create");
            symlink(program, path.join("exe")).expect("link");
        }
        let agents = ProcessAgents {
            root: &root,
            system: &OneGroup,
        };
        assert_eq!(agents.running(&[Instance::Owner]).expect("count"), 2);
    }

    #[test]
    fn a_stopped_app_has_no_agents() {
        let directory = tempfile::tempdir().expect("directory");
        let agents = ProcessAgents {
            root: &Root::at(directory.path()),
            system: &OneGroup,
        };
        assert_eq!(agents.running(&[Instance::Owner]).expect("count"), 0);
    }
}
