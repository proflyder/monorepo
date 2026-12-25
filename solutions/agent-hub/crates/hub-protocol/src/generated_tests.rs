use std::fmt::Write as _;

use sha2::{Digest as _, Sha256};

macro_rules! source {
    ($path:literal) => {
        (
            $path,
            include_str!(concat!("../../../../../packages/proto/", $path)),
        )
    };
}

#[test]
fn the_generated_code_comes_from_the_current_proto_files() {
    let sources = [
        source!("hub/adapter/v1/adapter.proto"),
        source!("hub/channel/v1/channel.proto"),
        source!("hub/channel/v1/denial.proto"),
        source!("hub/channel/v1/enrolment.proto"),
        source!("hub/channel/v1/grant.proto"),
        source!("hub/channel/v1/node.proto"),
        source!("hub/channel/v1/task.proto"),
        source!("hub/common/v1/common.proto"),
        source!("hub/tunnel/v1/tunnel.proto"),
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
        "a proto file changed: run solutions/agent-hub/crates/hub-protocol/generate.sh"
    );
}
