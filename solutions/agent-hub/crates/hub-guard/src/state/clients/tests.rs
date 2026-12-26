use p256::ecdsa::SigningKey;

use super::*;

fn key(seed: u8) -> PublicKey {
    let signing = SigningKey::from_slice(&[seed; 32]).expect("key");
    PublicKey::from_verifying(*signing.verifying_key()).expect("key")
}

fn client(channel: u8, approval: Option<u8>) -> Client {
    Client {
        name: format!("client {channel}"),
        role: Role::ROLE_OWNER,
        channel: key(channel),
        approval: approval.map(|seed| ApprovalKey::WebAuthn(key(seed))),
        apps: BTreeSet::from([AppId::parse("terminal").expect("app")]),
        enrolled_at: from_unix_ms(1000),
        last_seen: from_unix_ms(2000),
    }
}

#[cfg(unix)]
fn set_mode(directory: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;

    let mode = std::fs::Permissions::from_mode(mode);
    std::fs::set_permissions(directory, mode).expect("mode");
}

#[test]
fn a_list_survives_a_restart() {
    let directory = tempfile::tempdir().expect("directory");
    let path = directory.path().join("clients.json");
    let registry = ClientRegistry::load(path.clone()).expect("empty");
    registry.add(&client(1, Some(2))).expect("added");
    registry.add(&client(3, None)).expect("added");
    registry
        .replace_approval(&client(3, None).id(), ApprovalKey::Ecdsa(key(4)))
        .expect("replaced");
    let again = ClientRegistry::load(path).expect("loaded");
    assert_eq!(again.list(), registry.list());
    assert_eq!(again.by_key(&key(1)), Some(client(1, Some(2))));
}

#[test]
fn a_key_is_used_once() {
    let directory = tempfile::tempdir().expect("directory");
    let registry = ClientRegistry::load(directory.path().join("clients.json")).expect("empty");
    registry.add(&client(1, Some(2))).expect("added");
    for (channel, approval) in [(1, None), (2, None), (3, Some(1)), (3, Some(2))] {
        assert!(matches!(
            registry.add(&client(channel, approval)),
            Err(RegistryError::Duplicate)
        ));
    }
    assert!(matches!(
        registry.replace_approval(&client(1, None).id(), ApprovalKey::Ecdsa(key(1))),
        Err(RegistryError::Duplicate)
    ));
    assert!(matches!(
        registry.replace_approval(&client(9, None).id(), ApprovalKey::Ecdsa(key(9))),
        Err(RegistryError::Unknown)
    ));
}

#[cfg(unix)]
#[test]
fn an_addition_that_is_not_stored_does_not_count_and_a_removal_does() {
    let directory = tempfile::tempdir().expect("directory");
    let path = directory.path().join("clients.json");
    let registry = ClientRegistry::load(path.clone()).expect("empty");
    registry.add(&client(1, None)).expect("added");
    set_mode(directory.path(), 0o500);
    assert!(registry.add(&client(2, None)).is_err());
    assert_eq!(registry.list().len(), 1);
    assert!(registry.remove(&client(1, None).id()).is_err());
    assert!(registry.list().is_empty());
    set_mode(directory.path(), 0o700);
    registry.store_pending().expect("stored");
    assert!(
        ClientRegistry::load(path)
            .expect("loaded")
            .list()
            .is_empty()
    );
}

#[test]
fn a_damaged_list_is_refused() {
    let directory = tempfile::tempdir().expect("directory");
    let path = directory.path().join("clients.json");
    let registry = ClientRegistry::load(path.clone()).expect("empty");
    registry.add(&client(1, Some(2))).expect("added");
    registry.add(&client(3, None)).expect("added");
    let content = std::fs::read_to_string(&path).expect("content");
    let first = BASE64.encode(key(1).spki());
    let third = BASE64.encode(key(3).spki());
    for damaged in [
        content.replace("\"format\": 1", "\"format\": 2"),
        content.replace("owner", "admin"),
        content.replace("client 1", ""),
        content.replace("terminal", "../x"),
        content.replace(&third, &first),
        content.replace(&third, "AAAA"),
        content.replace("\"clients\"", "\"others\""),
        content[..content.len() / 2].to_owned(),
        String::new(),
    ] {
        assert_ne!(damaged, content);
        std::fs::write(&path, &damaged).expect("write");
        assert!(matches!(
            ClientRegistry::load(path.clone()),
            Err(RegistryError::Damaged)
        ));
    }
}

#[test]
fn the_list_has_a_limit() {
    let directory = tempfile::tempdir().expect("directory");
    let registry = ClientRegistry::load(directory.path().join("clients.json")).expect("empty");
    for seed in 0..MAX_LIST_ENTRIES {
        let seed = u8::try_from(seed + 1).expect("seed");
        registry.add(&client(seed, None)).expect("added");
    }
    assert!(matches!(
        registry.add(&client(250, None)),
        Err(RegistryError::Full)
    ));
}
