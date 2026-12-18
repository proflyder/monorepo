pub mod gpu;
pub mod windowed;

use crate::engine::Engine;

pub trait DesktopHost {
    fn name(&self) -> &'static str;
    fn run(self: Box<Self>, engine: Engine) -> anyhow::Result<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Pause(bool),
    Occluded(bool),
}

pub fn apply(engine: &mut Engine, signal: Signal) {
    match signal {
        Signal::Pause(on) => engine.set_paused(on),
        Signal::Occluded(on) => engine.set_occluded(on),
    }
}
