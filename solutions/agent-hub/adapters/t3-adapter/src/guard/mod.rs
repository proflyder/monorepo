mod link;
mod signals;
mod socket;
mod tasks;

use std::collections::BTreeSet;
use std::future::Future;

use hub_protocol::adapter::TaskCall;
use hub_protocol::channel::__buffa::oneof::task_response::Response;
use hub_protocol::channel::TaskResponse;

pub use link::{Link, LinkError};
pub use signals::SignalUplink;
pub use socket::GuardSocket;
pub use tasks::TaskLink;

pub trait TaskHandler: Send + Sync + 'static {
    fn set_access(&self, clients: BTreeSet<String>);

    fn handle(&self, call: TaskCall) -> impl Future<Output = TaskResponse> + Send;
}

pub fn respond(answer: impl Into<Response>) -> TaskResponse {
    TaskResponse {
        response: Some(answer.into()),
        ..TaskResponse::default()
    }
}
