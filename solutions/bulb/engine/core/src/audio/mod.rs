pub mod bands;
pub mod features;
pub mod permission;
#[cfg(target_os = "macos")]
pub mod sck;
pub mod select;
pub mod station;
pub mod tap;
#[cfg(windows)]
pub mod wasapi;

use crate::feed::Input;

pub trait AudioSource: Send {
    fn name(&self) -> &str;
    fn drain(&mut self, out: &mut Vec<Input>);
    fn status(&self) -> String {
        self.name().to_owned()
    }
    fn alive(&self) -> bool {
        true
    }
}

#[derive(Default)]
pub struct Silent;

impl AudioSource for Silent {
    fn name(&self) -> &'static str {
        "silent"
    }

    fn drain(&mut self, _: &mut Vec<Input>) {}
}

pub struct Scripted {
    frames: std::collections::VecDeque<Input>,
}

impl Scripted {
    #[must_use]
    pub fn new(frames: impl IntoIterator<Item = Input>) -> Self {
        Self {
            frames: frames.into_iter().collect(),
        }
    }
}

impl AudioSource for Scripted {
    fn name(&self) -> &'static str {
        "scripted"
    }

    fn drain(&mut self, out: &mut Vec<Input>) {
        out.extend(self.frames.drain(..));
    }
}
