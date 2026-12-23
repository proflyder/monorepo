#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

mod agent;
mod bus;
mod pcm;
mod policy;
mod service;
mod stock;

pub use service::{BtEvent, BtHandle, BtProbe, BtState, probe, spawn};

pub const SUPERVISOR_PROTOCOL: &str = "pulsar-bt-managed/1";

pub(crate) async fn shutdown_requested() {
    pulsar_core::supervisor().token().cancelled_owned().await;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    Playing,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtAction {
    Play,
    Pause,
    Stop,
    Next,
    Previous,
}

impl BtAction {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "play" => Self::Play,
            "pause" => Self::Pause,
            "stop" => Self::Stop,
            "next" => Self::Next,
            "prev" | "previous" => Self::Previous,
            _ => return None,
        })
    }

    pub(crate) fn method(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::Pause => "Pause",
            Self::Stop => "Stop",
            Self::Next => "Next",
            Self::Previous => "Previous",
        }
    }
}
