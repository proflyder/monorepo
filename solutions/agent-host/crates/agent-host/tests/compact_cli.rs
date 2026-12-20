use std::path::PathBuf;

use agent_host::InstanceConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn instance_dir() -> PathBuf {
    let path = std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    );
    std::fs::canonicalize(path).expect("instance dir")
}

async fn serve_one_dry_run_report(listener: TcpListener) -> String {
    let (mut stream, _) = listener.accept().await.expect("accept");
    let mut request = Vec::new();
    let mut buffer = [0_u8; 4096];
    while !String::from_utf8_lossy(&request).contains("dry_run") {
        let read = stream.read(&mut buffer).await.expect("read");
        if read == 0 {
            break;
        }
        request.extend_from_slice(&buffer[..read]);
    }
    let body = serde_json::json!({
        "sessions": [{
            "session": "chat_owner",
            "tokens": 200_000,
            "window": 258_400,
            "model": "gpt-6.3-astra",
            "used": 0.774,
            "decision": "would_compact"
        }]
    })
    .to_string();
    let response = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await.expect("write");
    String::from_utf8_lossy(&request).into_owned()
}

#[tokio::test]
async fn compact_cli_builds_its_client_and_prints_the_effective_window() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let server = tokio::spawn(serve_one_dry_run_report(listener));
    let text = format!(
        "
instance: compact-cli
state_dir: state
persona_file: persona.md
channels:
  app: {{}}
runner:
  kind: fake
api:
  listen: 127.0.0.1:{port}
  key_env: PATH
  completions_channel: app
  sessions_channel: app
"
    );
    let config = InstanceConfig::parse(&text, &instance_dir()).expect("config");
    let report = agent_host::compact_all(&config, true)
        .await
        .expect("compact report");
    let request = server.await.expect("server");
    assert!(request.starts_with("POST /api/compaction/run"));
    assert!(request.contains("\"dry_run\":true"));
    assert!(report.contains("chat_owner\t200000\t258400\t77%\tgpt-6.3-astra\twould_compact"));
}
