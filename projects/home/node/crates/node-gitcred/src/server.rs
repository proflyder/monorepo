use std::io;
use std::sync::Arc;
use std::time::Duration;

use home_secret::Secret;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;

use crate::broker::Broker;
use crate::credential::{MAX_REQUEST, REFUSAL};
use crate::github::TokenSource;

const CONNECTIONS: usize = 32;
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const ACCEPT_PAUSE: Duration = Duration::from_millis(200);

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

pub async fn serve<S: TokenSource>(broker: Arc<Broker<S>>, listener: UnixListener) {
    let slots = Arc::new(Semaphore::new(CONNECTIONS));
    loop {
        let Ok(slot) = Arc::clone(&slots).acquire_owned().await else {
            return;
        };
        match listener.accept().await {
            Ok((stream, _)) => {
                let broker = Arc::clone(&broker);
                tokio::spawn(async move {
                    if let Err(error) = handle(&broker, stream).await {
                        tracing::debug!(kind = ?error.kind(), "client left");
                    }
                    drop(slot);
                });
            }
            Err(error) => {
                tracing::warn!(%error, "accept failed");
                tokio::time::sleep(ACCEPT_PAUSE).await;
            }
        }
    }
}

async fn handle<S: TokenSource>(broker: &Broker<S>, mut stream: UnixStream) -> io::Result<()> {
    let uid = stream.peer_cred()?.uid();
    let mut input = Vec::new();
    timeout(
        READ_TIMEOUT,
        (&mut stream)
            .take(MAX_REQUEST as u64 + 1)
            .read_to_end(&mut input),
    )
    .await??;
    let answer = broker
        .answer(uid, &input, now())
        .await
        .unwrap_or_else(|refusal| {
            tracing::warn!(uid, reason = %refusal, result = "refused", "token");
            Secret::new(REFUSAL)
        });
    timeout(READ_TIMEOUT, async {
        stream.write_all(answer.expose().as_bytes()).await?;
        stream.shutdown().await
    })
    .await?
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt;

    use super::*;
    use crate::broker::tests::{FakeSource, config};

    async fn exchange(allowed_uid_offset: u32, request: &[u8]) -> String {
        let directory = tempfile::tempdir().expect("directory");
        let uid = directory.path().metadata().expect("metadata").uid();
        let path = directory.path().join("socket");
        let listener = UnixListener::bind(&path).expect("bind");
        let broker = Arc::new(Broker::new(
            config(uid + allowed_uid_offset),
            FakeSource::default(),
        ));
        let server = tokio::spawn(serve(broker, listener));
        let mut client = UnixStream::connect(&path).await.expect("connect");
        client.write_all(request).await.expect("write");
        client.shutdown().await.expect("shutdown");
        let mut answer = String::new();
        client.read_to_string(&mut answer).await.expect("read");
        server.abort();
        answer
    }

    #[tokio::test]
    async fn the_kernel_names_the_caller() {
        let request = b"protocol=https\nhost=github.com\npath=o/r\n\n";
        assert!(exchange(0, request).await.contains("password=r-0\n"));
        assert_eq!(exchange(5, request).await, REFUSAL);
    }

    #[tokio::test]
    async fn a_long_request_is_refused() {
        assert_eq!(exchange(0, &[b'a'; MAX_REQUEST + 1]).await, REFUSAL);
    }
}
