pub mod generated;
mod scenario;
mod scheduler;
mod text;
mod transport;

pub use generated::home::v1;
pub use scenario::{ScenarioClient, ScenarioError};
pub use scheduler::{SchedulerClient, SchedulerError};
pub use text::{error_detail, localized, localized_with};
pub use transport::{CaError, ReqwestTransport};

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use sha2::{Digest as _, Sha256};

    #[test]
    fn the_generated_code_comes_from_the_current_proto_files() {
        let sources = [
            (
                "alarms.proto",
                include_str!("../../../proto/home/v1/alarms.proto"),
            ),
            (
                "intercom.proto",
                include_str!("../../../proto/home/v1/intercom.proto"),
            ),
            (
                "scenario.proto",
                include_str!("../../../proto/home/v1/scenario.proto"),
            ),
            (
                "scheduler.proto",
                include_str!("../../../proto/home/v1/scheduler.proto"),
            ),
            (
                "text.proto",
                include_str!("../../../proto/home/v1/text.proto"),
            ),
        ];
        let mut current = String::new();
        for (name, source) in sources {
            for byte in Sha256::digest(source) {
                write!(current, "{byte:02x}").expect("string");
            }
            writeln!(current, "  {name}").expect("string");
        }
        assert_eq!(
            current,
            include_str!("generated/sources.sha256"),
            "a proto file changed: run packages/rust/home-proto/generate.sh"
        );
    }
}
