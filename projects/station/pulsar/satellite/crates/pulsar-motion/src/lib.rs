mod access;
mod bench;
mod extract;
mod hub;
mod pcm;
mod priority;
mod server;
mod tap;
pub mod wire;

pub use access::{Access, SharedAccess};
pub use bench::run as bench;
pub use extract::{Bands, Extractor, Frame, Hop, quantize, quantize_bands};
pub use pcm::SampleFormat;
pub use server::{MAX_CONNECTIONS, serve_on, spawn};
pub use tap::MotionTap;

pub const DEFAULT_PORT: u16 = 8929;
pub const PATH: &str = "/v1/motion";
pub const ALLOW_ENV: &str = "PULSAR_MOTION_ALLOW";
