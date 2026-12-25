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

use super::channel::{AdapterError, AdapterReader};
use super::link::AdapterLink;
use crate::access::TaskGrants;
use crate::session::wire;

const QUEUE: usize = 32;

struct Attached(Arc<AdapterLink>);

impl Drop for Attached {
    fn drop(&mut self) {
        self.0.detach();
    }
}

pub fn serve(
    link: Arc<AdapterLink>,
    app: AppId,
    grants: watch::Receiver<TaskGrants>,
    stream: Box<dyn ByteStream>,
) -> impl Future<Output = ()> + Send + 'static {
    let (reader, writer) = split(stream);
    let (outbox, calls) = mpsc::channel(QUEUE);
    link.attach(outbox);
    let attached = Attached(link);
    tracing::info!("the task adapter connected");
    async move {
        tokio::select! {
            () = send(writer, &app, grants, calls) => {}
            error = receive(AdapterReader::new(reader), &attached.0) => {
                tracing::info!(%error, "the task adapter left");
            }
        }
    }
}

async fn send<W: AsyncWrite + Unpin>(
    mut writer: W,
    app: &AppId,
    mut grants: watch::Receiver<TaskGrants>,
    mut calls: mpsc::Receiver<GuardToAdapter>,
) {
    grants.mark_changed();
    loop {
        let frame = tokio::select! {
            biased;
            changed = grants.changed() => match changed {
                Ok(()) => access_frame(grants.borrow_and_update().get(app)),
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
