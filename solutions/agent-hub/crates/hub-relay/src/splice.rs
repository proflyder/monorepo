use std::io;
use std::time::Duration;

use hub_transport::link::{LinkReader, LinkStream, LinkWriter};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::timeout;

const BUFFER: usize = 16 * 1024;
const FAREWELL: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Upstream {
    Finished,
    Released,
}

pub async fn splice(client: TcpStream, node: LinkStream) -> io::Result<()> {
    let (from_client, to_client) = client.into_split();
    let (from_node, to_node) = node.into_split();
    let down = down(from_node, to_client);
    let up = up(from_client, to_node);
    tokio::pin!(down, up);
    let upstream = tokio::select! {
        ended = &mut down => {
            ended?;
            up.await?;
            return Ok(());
        }
        ended = &mut up => ended?,
    };
    match upstream {
        Upstream::Finished => down.await,
        Upstream::Released => timeout(FAREWELL, down)
            .await
            .map_err(|_| io::ErrorKind::TimedOut)?,
    }
}

async fn down(mut node: LinkReader, mut client: impl AsyncWrite + Unpin) -> io::Result<()> {
    let mut buffer = vec![0; BUFFER];
    loop {
        let count = node.read(&mut buffer).await?;
        if count == 0 {
            return client.shutdown().await;
        }
        client.write_all(&buffer[..count]).await?;
    }
}

async fn up(mut client: impl AsyncRead + Unpin, mut node: LinkWriter) -> io::Result<Upstream> {
    let mut buffer = vec![0; BUFFER];
    loop {
        let count = tokio::select! {
            count = client.read(&mut buffer) => count?,
            () = node.released() => return Ok(Upstream::Released),
        };
        if count == 0 {
            node.shutdown().await?;
            return Ok(Upstream::Finished);
        }
        node.write_all(&buffer[..count]).await?;
    }
}
