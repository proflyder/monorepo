use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _, ReadBuf, copy_bidirectional};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use super::wire::FAREWELL;
use crate::access::StreamLease;

struct Gated<'a, S> {
    app: S,
    lease: &'a StreamLease,
}

impl<S> Gated<'_, S> {
    fn check(&self) -> io::Result<()> {
        if self.lease.is_valid() {
            Ok(())
        } else {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Gated<'_, S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.check()?;
        let before = buffer.filled().len();
        let result = Pin::new(&mut self.app).poll_read(context, buffer);
        self.lease
            .counters()
            .from_app(buffer.filled().len() - before);
        result
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Gated<'_, S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.check()?;
        let result = Pin::new(&mut self.app).poll_write(context, bytes);
        if let Poll::Ready(Ok(written)) = &result {
            self.lease.counters().to_app(*written);
        }
        result
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.app).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.app).poll_shutdown(context)
    }
}

pub async fn pump<C, A>(
    mut client: C,
    early: &[u8],
    app: A,
    lease: &StreamLease,
    closed: &CancellationToken,
) where
    C: AsyncRead + AsyncWrite + Unpin,
    A: AsyncRead + AsyncWrite + Unpin,
{
    let mut app = Gated { app, lease };
    let transfer = async {
        app.write_all(early).await?;
        copy_bidirectional(&mut client, &mut app).await
    };
    tokio::select! {
        biased;
        () = closed.cancelled() => {}
        _ = transfer => {}
    }
    drop(app);
    let _ = timeout(FAREWELL, client.shutdown()).await;
}
