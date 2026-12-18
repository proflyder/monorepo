mod extract;
mod hub;
mod pcm;
mod server;
mod tap;
pub mod wire;

pub use extract::{Extractor, quantize};
pub use pcm::SampleFormat;
pub use server::{serve_on, spawn};
pub use tap::MotionTap;

pub const DEFAULT_PORT: u16 = 8929;
pub const PATH: &str = "/v1/motion";
