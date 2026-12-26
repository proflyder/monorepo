use std::path::Path;

use hub_protocol::adapter::__buffa::oneof::{adapter_to_guard, guard_to_adapter};
use hub_protocol::adapter::{AdapterSignal, AdapterToGuard, GuardToAdapter, TaskAccess, TaskCall};
use hub_protocol::channel::__buffa::oneof::{task_request, task_response};
use hub_protocol::channel::TaskRequest;
use hub_protocol::common::{SignalAck, VersionRange};
use hub_protocol::frame;
use hub_testing::LocalListener;
use hub_transport::ByteStream;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::PATIENCE;

pub struct FakeGuard(LocalListener);

impl FakeGuard {
    pub fn bind(path: &Path) -> Self {
        Self(LocalListener::private(path).expect("socket"))
    }

    pub async fn accept(&self) -> GuardSide {
        let local = tokio::time::timeout(PATIENCE, self.0.accept())
            .await
            .expect("the adapter connects")
            .expect("accept");
        GuardSide {
            stream: local.stream,
            versions: Some((2, 2)),
            requests: 0,
        }
    }
}

pub struct GuardSide {
    pub stream: Box<dyn ByteStream>,
    pub versions: Option<(u32, u32)>,
    requests: u64,
}

impl GuardSide {
    pub async fn receive(&mut self) -> AdapterToGuard {
        let read = async {
            let length = self.stream.read_u32().await.expect("length");
            let mut body = vec![0; usize::try_from(length).expect("length")];
            self.stream.read_exact(&mut body).await.expect("body");
            frame::decode_body(&body).expect("message")
        };
        tokio::time::timeout(PATIENCE, read)
            .await
            .expect("the adapter answers")
    }

    pub async fn send(&mut self, request_id: u64, body: Option<guard_to_adapter::Body>) {
        let mut message = GuardToAdapter {
            request_id,
            body,
            ..GuardToAdapter::default()
        };
        if let Some((min, max)) = self.versions.take() {
            message.versions = buffa::MessageField::some(VersionRange {
                min,
                max,
                ..VersionRange::default()
            });
        }
        let bytes = frame::encode(&message).expect("frame");
        self.stream.write_all(&bytes).await.expect("write");
    }

    pub async fn access(&mut self, clients: &[&str]) {
        let access = TaskAccess {
            client_ids: clients.iter().map(ToString::to_string).collect(),
            ..TaskAccess::default()
        };
        self.send(0, Some(access.into())).await;
    }

    pub async fn signal(&mut self) -> AdapterSignal {
        let message = self.receive().await;
        let Some(adapter_to_guard::Body::Signal(signal)) = message.body else {
            panic!("not a signal: {message:?}");
        };
        *signal
    }

    pub async fn acknowledge(&mut self, signal: &AdapterSignal) {
        let ack = SignalAck {
            signal_id: signal.signal_id.clone(),
            ..SignalAck::default()
        };
        self.send(0, Some(ack.into())).await;
    }

    pub async fn ask(
        &mut self,
        client: &str,
        request: impl Into<task_request::Request>,
    ) -> task_response::Response {
        self.requests += 1;
        let request = TaskRequest {
            request: Some(request.into()),
            ..TaskRequest::default()
        };
        let call = TaskCall {
            client_id: client.to_owned(),
            request: buffa::MessageField::some(request),
            ..TaskCall::default()
        };
        self.send(self.requests, Some(call.into())).await;
        let message = self.receive().await;
        assert_eq!(message.request_id, self.requests);
        response(message)
    }
}

pub fn response(message: AdapterToGuard) -> task_response::Response {
    let Some(adapter_to_guard::Body::Task(response)) = message.body else {
        panic!("not a task answer: {message:?}");
    };
    response.response.expect("response")
}
