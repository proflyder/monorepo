use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::timeout;
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::in_time;

const QUIET: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub connections: usize,
    pub open: usize,
    pub received: Vec<u8>,
    pub sent: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manner {
    Echo,
    Flood,
    Deaf,
}

struct Server {
    seen: watch::Sender<Seen>,
    manner: Manner,
    stopping: CancellationToken,
}

pub struct RecordingApp {
    pub address: SocketAddr,
    seen: watch::Sender<Seen>,
    manner: Manner,
    running: Option<DropGuard>,
}

impl RecordingApp {
    pub async fn start(manner: Manner) -> Self {
        let mut app = Self {
            address: ([127, 0, 0, 1], 0).into(),
            seen: watch::Sender::default(),
            manner,
            running: None,
        };
        app.run().await;
        app
    }

    pub async fn run(&mut self) {
        let listener = TcpListener::bind(self.address).await.expect("app port");
        self.address = listener.local_addr().expect("address");
        let stopping = CancellationToken::new();
        let server = Arc::new(Server {
            seen: self.seen.clone(),
            manner: self.manner,
            stopping: stopping.clone(),
        });
        tokio::spawn(stopping.clone().run_until_cancelled_owned(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(server.clone().serve(stream));
            }
        }));
        self.running = Some(stopping.drop_guard());
    }

    pub fn stop(&mut self) {
        self.running = None;
    }

    #[must_use]
    pub fn seen(&self) -> Seen {
        self.seen.borrow().clone()
    }

    pub async fn until(&self, what: &str, reached: impl FnMut(&Seen) -> bool) -> Seen {
        let mut seen = self.seen.subscribe();
        let seen = in_time(what, seen.wait_for(reached)).await;
        seen.expect("the app exists").clone()
    }

    pub async fn until_stalled(&self) -> usize {
        let mut seen = self.seen.subscribe();
        let stalled = async { while timeout(QUIET, seen.changed()).await.is_ok() {} };
        in_time("the app stalls", stalled).await;
        self.seen().sent
    }

    pub fn assert_untouched(&self) {
        let seen = self.seen();
        assert_eq!((seen.connections, seen.received.len()), (0, 0));
    }
}

struct Open<'a>(&'a watch::Sender<Seen>);

impl Drop for Open<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|seen| seen.open -= 1);
    }
}

impl Server {
    async fn serve(self: Arc<Self>, stream: TcpStream) {
        self.seen.send_modify(|seen| {
            seen.connections += 1;
            seen.open += 1;
        });
        let open = Open(&self.seen);
        let work = async {
            match self.manner {
                Manner::Echo => self.echo(stream).await,
                Manner::Flood => self.flood(stream).await,
                Manner::Deaf => {
                    std::future::pending::<()>().await;
                    drop(stream);
                }
            }
        };
        self.stopping.run_until_cancelled(work).await;
        drop(open);
    }

    async fn echo(&self, mut stream: TcpStream) {
        let mut buffer = vec![0; 16 * 1024];
        while let Ok(count @ 1..) = stream.read(&mut buffer).await {
            self.seen
                .send_modify(|seen| seen.received.extend_from_slice(&buffer[..count]));
            if stream.write_all(&buffer[..count]).await.is_err() {
                return;
            }
        }
    }

    async fn flood(&self, mut stream: TcpStream) {
        while let Ok(count) = stream.write(&[7; 16 * 1024]).await {
            self.seen.send_modify(|seen| seen.sent += count);
        }
    }
}
