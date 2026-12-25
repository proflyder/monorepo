pub mod contract;
pub mod dsse;
pub mod enrolment;
pub mod frame;
#[allow(clippy::all, clippy::pedantic, clippy::nursery)]
mod generated;
pub mod key;
pub mod port;
pub mod signal;
pub mod statement;
pub mod version;

pub use generated::hub::adapter::v1 as adapter;
pub use generated::hub::channel::v1 as channel;
pub use generated::hub::common::v1 as common;
pub use generated::hub::tunnel::v1 as tunnel;

#[cfg(test)]
mod generated_tests;
