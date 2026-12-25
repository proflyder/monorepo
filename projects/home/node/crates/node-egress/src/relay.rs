use std::io;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::{Instant, timeout_at};

const BUFFER: usize = 16 * 1024;

pub async fn relay(
    left: impl AsyncRead + AsyncWrite + Unpin,
    right: impl AsyncRead + AsyncWrite + Unpin,
    idle: Duration,
) -> io::Result<()> {
    let (mut left_read, mut left_write) = tokio::io::split(left);
    let (mut right_read, mut right_write) = tokio::io::split(right);
    let mut upward = vec![0_u8; BUFFER];
    let mut downward = vec![0_u8; BUFFER];
    let mut left_open = true;
    let mut right_open = true;
    while left_open || right_open {
        let deadline = Instant::now() + idle;
        tokio::select! {
            read = left_read.read(&mut upward), if left_open => {
                left_open = forward(&upward, read?, &mut right_write, deadline).await?;
            }
            read = right_read.read(&mut downward), if right_open => {
                right_open = forward(&downward, read?, &mut left_write, deadline).await?;
            }
            () = tokio::time::sleep_until(deadline) => {
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
    }
    Ok(())
}

async fn forward(
    buffer: &[u8],
    length: usize,
    target: &mut (impl AsyncWrite + Unpin),
    deadline: Instant,
) -> io::Result<bool> {
    if length == 0 {
        timeout_at(deadline, target.shutdown()).await??;
        return Ok(false);
    }
    timeout_at(deadline, target.write_all(&buffer[..length])).await??;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bytes_flow_both_ways_and_a_half_close_is_passed_on() {
        let (mut client, left) = tokio::io::duplex(64);
        let (right, mut server) = tokio::io::duplex(64);
        let task = tokio::spawn(relay(left, right, Duration::from_secs(5)));
        client.write_all(b"question").await.expect("write");
        client.shutdown().await.expect("shutdown");
        let mut question = Vec::new();
        server.read_to_end(&mut question).await.expect("read");
        assert_eq!(question, b"question");
        server.write_all(b"answer").await.expect("write");
        drop(server);
        let mut answer = Vec::new();
        client.read_to_end(&mut answer).await.expect("read");
        assert_eq!(answer, b"answer");
        task.await.expect("join").expect("relay");
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_tunnel_is_closed() {
        let (_client, left) = tokio::io::duplex(64);
        let (right, _server) = tokio::io::duplex(64);
        let error = relay(left, right, Duration::from_secs(60))
            .await
            .expect_err("idle");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test(start_paused = true)]
    async fn a_peer_that_stops_reading_does_not_hold_the_tunnel() {
        let (mut client, left) = tokio::io::duplex(64);
        let (right, _server) = tokio::io::duplex(8);
        client.write_all(&[1; 64]).await.expect("write");
        let error = relay(left, right, Duration::from_secs(60))
            .await
            .expect_err("stalled");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}
