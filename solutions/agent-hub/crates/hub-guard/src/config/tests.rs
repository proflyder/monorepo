use hub_policy::{Policy as _, Term};
use hub_protocol::channel::Role;

use super::*;

const VALID: &str = "
node_name: lab
relay_address: 192.0.2.10:7443
relay_key: abababababababababababababababababababababababababababababababab
client_relay_address: relay.example.com:7444
android_app:
  package: org.example.app
  signing_certificate_sha256: cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd
apps:
  terminal:
    connect: tcp:127.0.0.1:8080
    max_duration_s: {owner: 28800, viewer: 3600}
  door:
    connect: unix:/run/node/app.sock
    adapter: {uid: 991, gid: 981, modes: [signals]}
    max_duration_s: {owner: 3600}
  tasks:
    adapter: {uid: 992, gid: 982, modes: [signals, tasks]}
    assistant: until_revoked
";

fn app(name: &str) -> AppId {
    AppId::parse(name).expect("app")
}

#[test]
fn a_full_configuration_is_read() {
    let config = NodeConfig::parse(VALID.as_bytes()).expect("config");
    assert_eq!(config.node_name, "lab");
    assert_eq!(
        config.android_app,
        Some(AndroidApp {
            package: "org.example.app".to_owned(),
            signing_certificate: [0xcd; 32],
        })
    );
    assert_eq!(
        config.apps[&app("terminal")].endpoint,
        Some(Endpoint::Tcp("127.0.0.1:8080".parse().expect("address")))
    );
    assert_eq!(
        config.apps[&app("door")].endpoint,
        Some(Endpoint::Unix("/run/node/app.sock".into()))
    );
    assert_eq!(
        config
            .rules
            .longest_term(Role::ROLE_VIEWER, &app("terminal")),
        Some(Term::Timed(Duration::from_secs(3600)))
    );
    assert_eq!(
        config
            .rules
            .longest_term(Role::ROLE_ASSISTANT, &app("terminal")),
        None
    );
    assert_eq!(
        config
            .rules
            .longest_term(Role::ROLE_ASSISTANT, &app("tasks")),
        Some(Term::UntilRevoked)
    );
}

#[test]
fn every_change_of_the_file_gives_another_revision() {
    let first = NodeConfig::parse(VALID.as_bytes()).expect("config");
    let changed = VALID.replace("viewer: 3600", "viewer: 3601");
    let second = NodeConfig::parse(changed.as_bytes()).expect("config");
    assert_ne!(first.rules.revision(), second.rules.revision());
}

#[test]
fn a_doubtful_configuration_is_refused() {
    for (from, to) in [
        ("tcp:127.0.0.1:8080", "tcp:192.0.2.1:8080"),
        ("tcp:127.0.0.1:8080", "tcp:0.0.0.0:8080"),
        ("tcp:127.0.0.1:8080", "tcp:127.0.0.1:0"),
        ("tcp:127.0.0.1:8080", "tcp:localhost:8080"),
        ("tcp:127.0.0.1:8080", "http://127.0.0.1:8080"),
        ("unix:/run/node/app.sock", "unix:app.sock"),
        ("    connect: tcp:127.0.0.1:8080\n", ""),
        ("owner: 28800", "owner: 0"),
        ("owner: 28800", "owner: 2592001"),
        ("owner: 28800", "owner: -1"),
        ("owner: 28800", "admin: 28800"),
        ("viewer: 3600", "assistant: 3600"),
        (
            "{owner: 3600}",
            "{owner: 3600}\n    assistant: until_revoked",
        ),
        ("until_revoked", "2592000"),
        ("owner: 28800", "owner: until_revoked"),
        ("[signals]", "[]"),
        ("[signals]", "[tasks]"),
        ("[signals]", "[other]"),
        ("[signals, tasks]", "[signals]"),
        (", gid: 981", ""),
        ("  terminal:", "  Terminal:"),
        ("node_name: lab", "node_name: \"a\\u001bb\""),
        ("node_name: lab", "node_name: ''"),
        ("node_name: lab", "unknown: 1\nnode_name: lab"),
        ("192.0.2.10:7443", "relay.example.com:7443"),
        ("192.0.2.10:7443", "192.0.2.10:0"),
        ("192.0.2.10:7443", "192.0.2.10"),
        ("package: org.example.app", "package: ''"),
        ("package: org.example.app", "package: app"),
        ("package: org.example.app", "package: org..app"),
        ("package: org.example.app", "package: org.example/app"),
        ("sha256: cdcd", "sha256: cd"),
        ("sha256: cd", "sha256: xd"),
        ("  package: org.example.app\n", ""),
        ("relay_key: ab", "relay_key: xb"),
        ("relay_key: abab", "relay_key: ab"),
        ("relay.example.com:7444", "'a b'"),
        ("node_name: lab\n", ""),
    ] {
        assert!(VALID.contains(from), "{from}");
        let text = VALID.replacen(from, to, 1);
        assert!(
            NodeConfig::parse(text.as_bytes()).is_err(),
            "{from} -> {to}"
        );
    }
    for text in [&b""[..], b"\xff", b"[1, 2]", b"node_name: [", b"~"] {
        assert!(NodeConfig::parse(text).is_err());
    }
}
