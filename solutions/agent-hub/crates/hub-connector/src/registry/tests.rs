use hub_identity::signer::Signer as _;
use hub_testing::signer;
use rand::rngs::StdRng;
use rand::{RngExt as _, SeedableRng as _};

use super::*;

fn endpoint(seed: u8) -> Endpoint {
    Endpoint {
        node_key: signer(seed).public_key().digest(),
        relay_address: "192.0.2.10:7443".to_owned(),
    }
}

fn app(name: &str) -> AppId {
    AppId::parse(name).expect("application")
}

fn alias(name: &str) -> Alias {
    Alias::parse(name).expect("alias")
}

fn with_nodes(seeds: &[u8]) -> Registry {
    let mut registry = Registry::default();
    for seed in seeds {
        registry
            .add(endpoint(*seed), None, "My Node", vec![app("terminal")])
            .expect("node");
    }
    registry
}

#[test]
fn every_node_gets_its_own_host_and_alias() {
    let registry = with_nodes(&[1, 2]);
    let [first, second] = registry.nodes() else {
        panic!("two nodes are expected");
    };
    assert_eq!(first.alias.as_str(), "my-node");
    assert_eq!(second.alias.as_str(), "my-node-2");
    assert_eq!(first.host, Ipv4Addr::new(127, 0, 0, 2));
    assert_eq!(second.host, Ipv4Addr::new(127, 0, 0, 3));
    assert_eq!(first.apps, second.apps);
}

#[test]
fn the_host_of_a_removed_node_is_not_given_away_again() {
    let mut registry = with_nodes(&[1]);
    registry.remove(&alias("my-node")).expect("removed");
    registry
        .add(endpoint(2), None, "", vec![])
        .expect("another node");
    assert_eq!(registry.nodes()[0].host, Ipv4Addr::new(127, 0, 0, 3));
    assert_eq!(registry.nodes()[0].alias.as_str(), "node");
}

#[test]
fn a_node_or_alias_is_added_once() {
    let mut registry = with_nodes(&[1]);
    assert_eq!(
        registry.add(endpoint(1), None, "other", vec![]),
        Err(RegistryError::AlreadyEnrolled)
    );
    assert_eq!(
        registry.add(endpoint(2), Some(alias("my-node")), "other", vec![]),
        Err(RegistryError::AliasTaken)
    );
}

#[test]
fn ports_are_unique_within_a_node() {
    let mut registry = with_nodes(&[1]);
    let node = alias("my-node");
    let (terminal, editor) = (app("terminal"), app("editor"));
    assert_eq!(registry.add_apps(&node, [editor.clone()]), Ok(true));
    assert_eq!(registry.add_apps(&node, [editor.clone()]), Ok(false));
    assert_eq!(registry.nodes()[0].apps[1].port, FIRST_PORT + 1);
    for port in [FIRST_PORT, 80] {
        assert_eq!(
            registry.set_port(&node, &editor, port),
            Err(RegistryError::Port)
        );
    }
    assert_eq!(registry.set_port(&node, &terminal, 50_000), Ok(()));
    assert_eq!(
        registry.set_port(&node, &app("other"), 50_001),
        Err(RegistryError::UnknownApp)
    );
}

#[test]
fn the_file_survives_a_round_trip_and_keeps_removed_hosts_reserved() {
    let directory = tempfile::tempdir().expect("directory");
    let store = RegistryStore::open(directory.path()).expect("store");
    assert_eq!(store.load().expect("empty"), Registry::default());
    store
        .update(|registry| {
            *registry = with_nodes(&[1, 2]);
            registry.remove(&alias("my-node-2"))
        })
        .expect("update");
    let loaded = store.load().expect("load");
    assert_eq!(loaded.nodes().len(), 1);
    assert_eq!(loaded.next_host, 4);
}

#[test]
fn a_failed_change_writes_nothing() {
    let directory = tempfile::tempdir().expect("directory");
    let store = RegistryStore::open(directory.path()).expect("store");
    let result = store.update(|registry| {
        *registry = with_nodes(&[1]);
        Err::<(), _>(RegistryError::Port)
    });
    assert!(result.is_err());
    assert_eq!(store.load().expect("empty"), Registry::default());
}

#[test]
fn one_agent_runs_per_directory() {
    let directory = tempfile::tempdir().expect("directory");
    let store = RegistryStore::open(directory.path()).expect("store");
    let held = store.lock_agent().expect("lock");
    assert!(matches!(store.lock_agent(), Err(StoreError::Running)));
    drop(held);
    assert!(store.lock_agent().is_ok());
}

#[test]
fn a_file_that_opens_the_network_or_mixes_hosts_is_refused() {
    let valid = String::from_utf8(file::encode(&with_nodes(&[1, 2]))).expect("text");
    assert!(file::decode(valid.as_bytes()).is_ok());
    for (from, to) in [
        ("127.0.0.2", "0.0.0.0"),
        ("127.0.0.2", "192.0.2.5"),
        ("127.0.0.2", "127.0.0.1"),
        ("127.0.0.2", "127.5.0.2"),
        ("127.0.0.2", "127.0.255.255"),
        ("127.0.0.2", "127.0.0.3"),
        ("127.0.0.2", "127.0.0.9"),
        ("my-node-2", "my-node"),
        ("\"format\": 1", "\"format\": 2"),
        ("\"format\": 1", "\"format\": 1, \"extra\": 1"),
        ("41000", "80"),
        ("192.0.2.10:7443", ""),
    ] {
        let changed = valid.replacen(from, to, 1);
        assert_ne!(changed, valid, "{from}");
        assert_eq!(file::decode(changed.as_bytes()), Err(FormatError), "{to}");
    }
}

#[test]
fn a_file_cannot_make_the_next_node_use_a_reserved_host() {
    let empty = String::from_utf8(file::encode(&Registry::default())).expect("text");
    assert!(file::decode(empty.as_bytes()).is_ok());
    for number in [0, 1] {
        let changed = empty.replacen("\"next_host\": 2", &format!("\"next_host\": {number}"), 1);
        assert_ne!(changed, empty);
        assert_eq!(file::decode(changed.as_bytes()), Err(FormatError));
    }
}

#[test]
fn damaged_files_never_give_a_registry_with_a_foreign_address() {
    let valid = file::encode(&with_nodes(&[1, 2, 3]));
    let mut random = StdRng::seed_from_u64(7);
    for _ in 0..20_000 {
        let mut bytes = valid.clone();
        for _ in 0..random.random_range(1..4) {
            let place = random.random_range(0..bytes.len());
            bytes[place] = random.random();
        }
        if let Ok(registry) = file::decode(&bytes) {
            assert!(registry.nodes().iter().all(Node::is_valid));
            let given = (FIRST_HOST..=LAST_HOST).take_while(|number| *number < registry.next_host);
            let given: HashSet<_> = given.map(host_address).collect();
            assert!(
                registry
                    .nodes()
                    .iter()
                    .all(|node| given.contains(&node.host))
            );
        }
    }
}
