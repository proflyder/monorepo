use std::sync::Arc;

use hub_identity::signer::Signer as _;
use hub_testing::signer;
use hub_transport::tls::{CHANNEL, PinnedKey, TUNNEL, TlsClient, TlsIdentity};
use rand::rngs::StdRng;
use rand::{RngExt as _, SeedableRng as _};
use tokio::io::{AsyncWriteExt as _, duplex};

use super::*;

const NODE_SEED: u8 = 1;

fn node() -> NodeId {
    NodeId::from(signer(NODE_SEED).public_key().digest())
}

async fn recorded(profile: hub_transport::tls::Profile) -> Vec<u8> {
    let key = Arc::new(signer(2));
    let identity = TlsIdentity::new(key.clone()).expect("identity");
    let pin = Arc::new(PinnedKey(key.public_key().digest()));
    let client = TlsClient::new(profile, &identity, pin).expect("client");
    let (near, mut far) = duplex(64 * 1024);
    let connecting = tokio::spawn(async move { client.connect_to(&node(), near).await });
    let mut bytes = vec![0; 64 * 1024];
    let count = far.read(&mut bytes).await.expect("hello");
    connecting.abort();
    bytes.truncate(count);
    bytes
}

fn parse(chunks: &[&[u8]]) -> Result<Option<NodeId>, HelloError> {
    let mut reader = HelloReader::default();
    for chunk in chunks {
        if let Some(node) = reader.push(chunk)? {
            return Ok(Some(node));
        }
    }
    Ok(None)
}

#[tokio::test]
async fn a_hello_is_routed_however_it_is_split() {
    let hello = recorded(CHANNEL).await;
    assert!(hello.len() > 1200, "a hybrid key share is expected");
    assert_eq!(parse(&[&hello]), Ok(Some(node())));
    let bytes: Vec<&[u8]> = hello.chunks(1).collect();
    assert_eq!(parse(&bytes), Ok(Some(node())));
    for cut in (1..hello.len()).step_by(37) {
        let (head, tail) = hello.split_at(cut);
        assert_eq!(parse(&[head]), Ok(None));
        assert_eq!(parse(&[head, tail]), Ok(Some(node())));
    }
}

#[tokio::test]
async fn the_bytes_are_replayed_unchanged() {
    let hello = recorded(CHANNEL).await;
    let (mut client, mut relay) = duplex(64);
    let sent = [&hello[..], b"early bytes"].concat();
    let expected = sent.clone();
    let writing = tokio::spawn(async move {
        client.write_all(&sent).await.expect("write");
        client
    });
    let parsed = read(&mut relay).await.expect("hello");
    let mut replayed = parsed.bytes;
    drop(writing);
    assert!(expected.starts_with(&replayed));
    replayed.truncate(hello.len());
    assert_eq!(replayed, hello);
}

#[tokio::test]
async fn a_hello_without_a_node_name_is_refused() {
    let nameless = recorded(TUNNEL).await;
    assert_eq!(parse(&[&nameless]), Err(HelloError::Name));
    let mut foreign = recorded(CHANNEL).await;
    let suffix = b".hub.internal";
    let at = foreign
        .windows(suffix.len())
        .position(|window| window == suffix)
        .expect("server name");
    foreign[at + 1] = b'p';
    assert_eq!(parse(&[&foreign]), Err(HelloError::Name));
}

#[tokio::test]
async fn an_endless_hello_stops_at_the_limit() {
    let (mut client, mut relay) = duplex(1024);
    let writing = tokio::spawn(async move {
        let record = [&[22, 3, 1, 64, 0, 1, 0, 255, 255][..], &[0; 4096]].concat();
        while client.write_all(&record).await.is_ok() {}
    });
    let error = read(&mut relay).await.expect_err("limit");
    assert!(matches!(
        error,
        HelloError::TooLarge | HelloError::Malformed
    ));
    drop(relay);
    writing.await.expect("the writer sees the closed stream");

    let mut reader = HelloReader::default();
    let oversized = vec![0; MAX_HELLO_BYTES + 1];
    assert_eq!(reader.push(&oversized), Err(HelloError::TooLarge));
}

#[tokio::test]
async fn damaged_and_random_input_never_panics_and_yields_only_valid_names() {
    let hello = recorded(CHANNEL).await;
    let mut random = StdRng::seed_from_u64(0x6875_6201);
    for _ in 0..20_000 {
        let mut input = hello.clone();
        for _ in 0..random.random_range(1..8) {
            let at = random.random_range(0..input.len());
            input[at] = random.random();
        }
        input.truncate(random.random_range(1..=input.len()));
        let cut = random.random_range(0..input.len());
        let (head, tail) = input.split_at(cut);
        if let Ok(Some(found)) = parse(&[head, tail]) {
            assert_eq!(found.as_str().len(), node().as_str().len());
        }
    }
    for _ in 0..20_000 {
        let length: u8 = random.random_range(1..=255);
        let mut input: Vec<u8> = (0..length).map(|_| random.random()).collect();
        if random.random_bool(0.5) {
            input.splice(..0, [22, 3, 1, 0, length, 1, 0, 0]);
        }
        assert!(!matches!(parse(&[&input]), Ok(Some(_))));
    }
}
