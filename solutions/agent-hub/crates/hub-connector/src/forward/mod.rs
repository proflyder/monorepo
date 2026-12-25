mod gate;
mod listener;
mod stream;

pub use gate::Gate;
pub use listener::{BindError, Forwarder, LoopbackBinder, StdBinder};

use std::net::SocketAddrV4;

use hub_protocol::key::AppId;

use crate::channels::Endpoint;
use crate::registry::{Alias, Node, Registry};
use crate::session::CallError;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Route {
    pub node: Alias,
    pub endpoint: Endpoint,
    pub app: AppId,
    pub address: SocketAddrV4,
}

#[must_use]
pub fn routes(registry: &Registry) -> Vec<Route> {
    registry.nodes().iter().flat_map(node_routes).collect()
}

fn node_routes(node: &Node) -> impl Iterator<Item = Route> {
    node.apps.iter().map(|route| Route {
        node: node.alias.clone(),
        endpoint: node.endpoint.clone(),
        app: route.app.clone(),
        address: SocketAddrV4::new(node.host, route.port),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("a program that is not allowed tried to connect")]
    ForeignProgram,
    #[error("the program behind a connection could not be determined")]
    UnknownProgram,
    #[error("the list of nodes cannot be read")]
    Suspended,
    #[error("too many connections")]
    Busy,
    #[error(transparent)]
    Node(#[from] CallError),
}

pub trait Observer: Send + Sync + 'static {
    fn refused(&self, route: &Route, refusal: Refusal);
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Silent;

impl Observer for Silent {
    fn refused(&self, _: &Route, _: Refusal) {}
}
