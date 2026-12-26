use std::os::unix::fs::chown;
use std::path::Path;
use std::process::{Command, Stdio};

use node_release::system::{CommandError, System, complete};

#[derive(Clone, Copy, Debug, Default)]
pub struct Linux;

impl System for Linux {
    fn run(&self, program: &str, arguments: &[&str]) -> Result<String, CommandError> {
        complete(Command::new(program).args(arguments).stdin(Stdio::null()))
    }

    fn own(&self, path: &Path, user: u32, group: u32) -> std::io::Result<()> {
        chown(path, Some(user), Some(group))
    }
}
