use std::cell::RefCell;
use std::path::Path;

use node_release::system::{CommandError, System};

#[derive(Default)]
pub struct FakeSystem {
    pub calls: RefCell<Vec<String>>,
    pub failing: RefCell<Vec<String>>,
}

impl FakeSystem {
    pub fn failing(parts: &[&str]) -> Self {
        Self {
            failing: RefCell::new(parts.iter().map(|&part| part.to_owned()).collect()),
            ..Self::default()
        }
    }

    pub fn called(&self, part: &str) -> bool {
        self.calls.borrow().iter().any(|call| call.contains(part))
    }

    pub fn position(&self, part: &str) -> usize {
        self.calls
            .borrow()
            .iter()
            .position(|call| call.contains(part))
            .unwrap_or_else(|| panic!("{part} was not called: {:#?}", self.calls.borrow()))
    }
}

impl System for FakeSystem {
    fn run(&self, program: &str, arguments: &[&str]) -> Result<String, CommandError> {
        let call = format!("{program} {}", arguments.join(" "));
        let fails = self
            .failing
            .borrow()
            .iter()
            .any(|part| call.contains(part.as_str()));
        self.calls.borrow_mut().push(call);
        if fails {
            return Err(CommandError::Failed {
                program: program.to_owned(),
                status: "exit status: 1".to_owned(),
                message: String::new(),
            });
        }
        Ok(String::new())
    }

    fn own(&self, _: &Path, _: u32, _: u32) -> std::io::Result<()> {
        Ok(())
    }
}
