use std::io::ErrorKind;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use windows_owner::Sid;
use windows_owner::endpoint::{Listener, connect, remove};
use windows_owner::process::own_sid;

use crate::file::private_directory;

#[tokio::test]
async fn a_server_may_speak_first_and_end_the_conversation() {
    let (_parent, directory) = private_directory();
    let path = directory.join("pairing");
    let own = own_sid().expect("own");
    let listener = Listener::bind(&path).expect("listener");
    for round in 0..3 {
        let calling = tokio::spawn({
            let path = path.clone();
            async move { connect(&path, own).await.expect("connect") }
        });
        let (mut server, user) = listener.accept().await.expect("accept");
        assert_eq!(user, own);
        server.write_all(&[round; 1000]).await.expect("write");
        drop(server);
        let mut answer = Vec::new();
        let mut client = calling.await.expect("client");
        client.read_to_end(&mut answer).await.expect("read");
        assert_eq!(answer, [round; 1000]);
    }
}

#[tokio::test]
async fn several_clients_at_once_are_served() {
    let (_parent, directory) = private_directory();
    let path = directory.join("control");
    let own = own_sid().expect("own");
    let listener = Listener::bind(&path).expect("listener");
    let clients: Vec<_> = (0..8)
        .map(|_| {
            let path = path.clone();
            tokio::spawn(async move { connect(&path, own).await.expect("connect") })
        })
        .collect();
    let mut servers = Vec::new();
    for _ in 0..clients.len() {
        servers.push(listener.accept().await.expect("accept"));
    }
    for client in clients {
        client.await.expect("client");
    }
}

#[tokio::test]
async fn a_client_that_left_does_not_block_the_next_one() {
    let (_parent, directory) = private_directory();
    let path = directory.join("control");
    let own = own_sid().expect("own");
    let listener = Listener::bind(&path).expect("listener");
    drop(connect(&path, own).await.expect("connect"));
    let _ = listener.accept().await;
    let _client = connect(&path, own).await.expect("connect");
    let (_, user) = listener.accept().await.expect("accept");
    assert_eq!(user, own);
}

#[tokio::test]
async fn a_stale_or_foreign_endpoint_is_refused() {
    let (_parent, directory) = private_directory();
    let path = directory.join("control");
    let own = own_sid().expect("own");
    let missing = connect(&path, own).await.expect_err("missing");
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    let listener = Listener::bind(&path).expect("listener");
    let foreign = connect(&path, Sid::LOCAL_SYSTEM)
        .await
        .expect_err("foreign");
    assert_eq!(foreign.kind(), ErrorKind::PermissionDenied);
    drop(listener);
    assert_eq!(
        connect(&path, own).await.expect_err("stale").kind(),
        ErrorKind::NotFound
    );
    Listener::bind(&path).expect("again");
    remove(&path).expect("remove");
    assert!(!path.exists());
    std::fs::write(&path, r"\\.\pipe\other").expect("write");
    let _ = connect(&path, own).await.expect_err("not an endpoint");
}
