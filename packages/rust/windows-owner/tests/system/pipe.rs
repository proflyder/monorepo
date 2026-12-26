use std::io::{ErrorKind, Result};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer};
use windows_owner::Sid;
use windows_owner::pipe::{Instance, client_sid, connect, listen, listen_with};
use windows_owner::process::own_sid;

use crate::other_user::OtherUser;

const FOR_EVERYONE: &str = "D:P(A;;GA;;;WD)";
const ANONYMOUS: u32 = 0;

fn name(test: &str) -> String {
    format!(r"\\.\pipe\windows-owner-{test}-{}", std::process::id())
}

async fn sid_after_first_byte(
    server: &mut NamedPipeServer,
    mut client: NamedPipeClient,
) -> Result<Sid> {
    server.connect().await.expect("client");
    client.write_all(b"1").await.expect("write");
    assert_eq!(server.read_u8().await.expect("read"), b'1');
    client_sid(server)
}

#[tokio::test]
async fn both_ends_recognise_the_same_user() {
    let name = name("own");
    let mut server = listen(&name, Instance::First).expect("server");
    assert!(listen(&name, Instance::First).is_err());
    let client = connect(&name, own_sid().expect("own"))
        .await
        .expect("connect");
    let sid = sid_after_first_byte(&mut server, client)
        .await
        .expect("sid");
    assert_eq!(sid, own_sid().expect("own"));
    listen(&name, Instance::Further).expect("further instance");
}

#[tokio::test]
async fn the_pipe_does_not_open_for_another_user() {
    let name = name("closed");
    let _server = listen(&name, Instance::First).expect("server");
    let refused = OtherUser::log_on().act(|| ClientOptions::new().open(&name));
    assert_eq!(
        refused.expect_err("refusal").kind(),
        ErrorKind::PermissionDenied
    );
}

#[tokio::test]
async fn another_user_is_named_when_the_access_list_lets_it_in() {
    let name = name("open");
    let mut server = listen_with(&name, Instance::First, FOR_EVERYONE).expect("server");
    let client = OtherUser::log_on().act(|| ClientOptions::new().open(&name).expect("open"));
    let sid = sid_after_first_byte(&mut server, client)
        .await
        .expect("sid");
    assert!(sid.to_string().starts_with("S-1-5-21-"));
    assert_ne!(sid, own_sid().expect("own"));
}

#[tokio::test]
async fn a_client_without_a_name_is_refused() {
    let name = name("anonymous");
    let mut server = listen(&name, Instance::First).expect("server");
    let client = ClientOptions::new()
        .security_qos_flags(ANONYMOUS)
        .open(&name)
        .expect("open");
    assert!(sid_after_first_byte(&mut server, client).await.is_err());
}

#[tokio::test]
async fn a_pipe_of_another_user_is_not_trusted() {
    let name = name("foreign");
    let _server = OtherUser::log_on()
        .act(|| listen_with(&name, Instance::First, FOR_EVERYONE).expect("server"));
    let refused = connect(&name, own_sid().expect("own"))
        .await
        .expect_err("refusal");
    assert_eq!(refused.kind(), ErrorKind::PermissionDenied);
}

#[tokio::test]
async fn a_client_is_known_before_it_writes() {
    let name = name("silent");
    let server = listen_with(&name, Instance::First, FOR_EVERYONE).expect("server");
    let other = OtherUser::log_on();
    let _client = other.act(|| ClientOptions::new().open(&name).expect("open"));
    server.connect().await.expect("client");
    let sid = client_sid(&server).expect("sid");
    assert!(sid.to_string().starts_with("S-1-5-21-"));
    assert_ne!(sid, own_sid().expect("own"));
}
