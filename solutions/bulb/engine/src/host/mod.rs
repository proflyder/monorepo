pub mod gpu;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(target_os = "macos")]
pub mod mac_pictures;
pub mod plan;
pub mod wallpaper;
#[cfg(windows)]
pub mod win;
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
