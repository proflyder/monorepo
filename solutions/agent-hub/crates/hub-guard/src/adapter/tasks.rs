use std::collections::BTreeSet;
use std::sync::Arc;

use hub_protocol::adapter::adapter_to_guard::Body;
use hub_protocol::adapter::{GuardToAdapter, TaskAccess};
use hub_protocol::common::VersionRange;
use hub_protocol::contract::ADAPTER_VERSIONS;
use hub_protocol::key::{AppId, ClientId};
use hub_transport::ByteStream;
use tokio::io::{AsyncRead, AsyncWrite, split};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::channel::{AdapterError, AdapterReader};
use super::link::AdapterLink;
use crate::access::TaskGrants;
use crate::session::wire;

const QUEUE: usize = 32;

#[derive(Clone)]
pub struct AccessNews {
    pub app: AppId,
    pub grants: watch::Receiver<TaskGrants>,
    pub withdrawn: CancellationToken,
}

struct Attached(Arc<AdapterLink>);

impl Drop for Attached {
    fn drop(&mut self) {
        self.0.detach();
    }
}

pub fn serve(
    link: Arc<AdapterLink>,
    access: AccessNews,
    stream: Box<dyn ByteStream>,
) -> impl Future<Output = ()> + Send + 'static {
    let (reader, writer) = split(stream);
    let (outbox, calls) = mpsc::channel(QUEUE);
    link.attach(outbox);
    let attached = Attached(link);
    tracing::info!("the task adapter connected");
    async move {
        tokio::select! {
            () = send(writer, access, calls) => {}
            error = receive(AdapterReader::new(reader), &attached.0) => {
                tracing::info!(%error, "the task adapter left");
            }
        }
    }
}

async fn send<W: AsyncWrite + Unpin>(
    mut writer: W,
    AccessNews {
        app,
        mut grants,
        withdrawn,
    }: AccessNews,
    mut calls: mpsc::Receiver<GuardToAdapter>,
) {
    grants.mark_changed();
    let mut end_is_untold = true;
    loop {
        let frame = tokio::select! {
            biased;
            () = withdrawn.cancelled() => {
                if end_is_untold {
                    let _ = wire::send(&mut writer, &access_frame(None)).await;
                }
                return;
            }
            changed = grants.changed() => match changed {
                Ok(()) => {
                    let clients = grants.borrow_and_update().get(&app).cloned();
                    let clients = clients.filter(|clients| !clients.is_empty());
                    end_is_untold = clients.is_some();
                    access_frame(clients.as_ref())
                }
                Err(_) => return,
            },
            call = calls.recv() => match call {
                Some(call) => call,
                None => return,
            },
        };
        if wire::send(&mut writer, &frame).await.is_err() {
            return;
        }
    }
}

fn access_frame(clients: Option<&BTreeSet<ClientId>>) -> GuardToAdapter {
    let client_ids = clients.into_iter().flatten().map(ClientId::to_string);
    GuardToAdapter {
        versions: VersionRange::from(ADAPTER_VERSIONS).into(),
        body: TaskAccess {
            client_ids: client_ids.collect(),
            ..TaskAccess::default()
        }
        .into(),
        ..GuardToAdapter::default()
    }
}

async fn receive<R: AsyncRead + Unpin>(
    mut reader: AdapterReader<R>,
    link: &AdapterLink,
) -> AdapterError {
    loop {
        match reader.next().await {
            Ok(frame) => match frame.body {
                Some(Body::Task(response)) => link.answer(frame.request_id, *response),
                Some(Body::Signal(_)) => return AdapterError::Mode,
                None => tracing::debug!("the adapter sent an unknown message"),
            },
            Err(error) => return error,
        }
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::adapter::guard_to_adapter::Body as FromGuard;
    use tokio::io::duplex;

    use super::*;
    use crate::session::wire::FrameChannel;

    const IDLE: std::time::Duration = std::time::Duration::from_secs(30);

    #[tokio::test]
    async fn an_adapter_that_comes_as_its_access_goes_is_told_once() {
        let (peer, stream) = duplex(1024);
        let (_publish, grants) = watch::channel(TaskGrants::new());
        let (_outbox, calls) = mpsc::channel(QUEUE);
        let withdrawn = CancellationToken::new();
        withdrawn.cancel();
        let access = AccessNews {
            app: AppId::parse("tasks").expect("app"),
            grants,
            withdrawn,
        };
        send(stream, access, calls).await;
        let mut channel = FrameChannel::new(peer);
        let frame: GuardToAdapter = channel.next(IDLE).await.expect("frame");
        let Some(FromGuard::TaskAccess(access)) = frame.body else {
            panic!("no access: {frame:?}");
        };
        assert!(access.client_ids.is_empty());
        assert!(channel.next::<GuardToAdapter>(IDLE).await.is_err());
    }
}
