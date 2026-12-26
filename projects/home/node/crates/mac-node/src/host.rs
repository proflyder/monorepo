use std::os::unix::fs::chown;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use node_release::system::{CommandError, System, complete};

use crate::layout::SYSTEM_PATH;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Person<'a> {
    pub uid: u32,
    pub gid: u32,
    pub home: &'a Path,
}

pub trait Host: System {
    fn run_as(
        &self,
        person: Person<'_>,
        program: &str,
        arguments: &[&str],
    ) -> Result<String, CommandError>;

    fn feed_as(
        &self,
        person: Person<'_>,
        program: &str,
        arguments: &[&str],
    ) -> Result<String, CommandError>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Mac;

#[must_use]
pub fn clean(program: &str, arguments: &[&str]) -> Command {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .env_clear()
        .env("PATH", SYSTEM_PATH)
        .current_dir("/");
    command
}

fn personal(person: Person<'_>, program: &str, arguments: &[&str]) -> Command {
    let mut command = clean(program, arguments);
    command.env("HOME", person.home);
    if rustix::process::geteuid().as_raw() != person.uid {
        command.uid(person.uid).gid(person.gid);
    }
    command
}

impl System for Mac {
    fn run(&self, program: &str, arguments: &[&str]) -> Result<String, CommandError> {
        complete(clean(program, arguments).stdin(Stdio::null()))
    }

    fn own(&self, path: &Path, user: u32, group: u32) -> std::io::Result<()> {
        chown(path, Some(user), Some(group))
    }
}

impl Host for Mac {
    fn run_as(
        &self,
        person: Person<'_>,
        program: &str,
        arguments: &[&str],
    ) -> Result<String, CommandError> {
        complete(personal(person, program, arguments).stdin(Stdio::null()))
    }

    fn feed_as(
        &self,
        person: Person<'_>,
        program: &str,
        arguments: &[&str],
    ) -> Result<String, CommandError> {
        complete(personal(person, program, arguments).stdin(Stdio::inherit()))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use node_testing::system::FakeSystem;

    use super::*;

    type Answer = Box<dyn Fn(&str) -> Option<String>>;

    #[derive(Default)]
    pub struct FakeHost {
        pub system: FakeSystem,
        pub answers: RefCell<Vec<Answer>>,
        pub owned: RefCell<Vec<(std::path::PathBuf, u32, u32)>>,
    }

    impl FakeHost {
        pub fn failing(parts: &[&str]) -> Self {
            Self {
                system: FakeSystem::failing(parts),
                ..Self::default()
            }
        }

        pub fn answer(&self, part: &'static str, text: impl Into<String>) {
            let text = text.into();
            self.answers.borrow_mut().push(Box::new(move |call| {
                call.contains(part).then(|| text.clone())
            }));
        }

        pub fn calls(&self) -> Vec<String> {
            self.system.calls.borrow().clone()
        }
    }

    impl System for FakeHost {
        fn run(&self, program: &str, arguments: &[&str]) -> Result<String, CommandError> {
            let default = self.system.run(program, arguments)?;
            let call = format!("{program} {}", arguments.join(" "));
            Ok(self
                .answers
                .borrow()
                .iter()
                .find_map(|answer| answer(&call))
                .unwrap_or(default))
        }

        fn own(&self, path: &Path, user: u32, group: u32) -> std::io::Result<()> {
            self.owned.borrow_mut().push((path.to_owned(), user, group));
            Ok(())
        }
    }

    impl Host for FakeHost {
        fn run_as(
            &self,
            person: Person<'_>,
            program: &str,
            arguments: &[&str],
        ) -> Result<String, CommandError> {
            self.run(&format!("as {} {program}", person.uid), arguments)
        }

        fn feed_as(
            &self,
            person: Person<'_>,
            program: &str,
            arguments: &[&str],
        ) -> Result<String, CommandError> {
            self.run(&format!("feed {} {program}", person.uid), arguments)
        }
    }

    #[test]
    fn a_command_gets_no_variable_of_the_caller() {
        let person = Person {
            uid: rustix::process::geteuid().as_raw(),
            gid: rustix::process::getegid().as_raw(),
            home: Path::new("/var/empty"),
        };
        let root = Mac.run("/usr/bin/env", &[]).expect("env");
        assert_eq!(root, format!("PATH={SYSTEM_PATH}\n"));
        let own = Mac.run_as(person, "/usr/bin/env", &[]).expect("env");
        let mut lines: Vec<_> = own.lines().collect();
        lines.sort_unstable();
        assert_eq!(lines, ["HOME=/var/empty", &format!("PATH={SYSTEM_PATH}")]);
    }
}
