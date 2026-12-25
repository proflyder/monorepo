use std::net::Ipv4Addr;

use hub_protocol::key::{AppId, KeyDigest};
use serde::{Deserialize, Serialize};

use super::{Alias, AppRoute, Node, Registry};
use crate::channels::Endpoint;

const FORMAT: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the list of nodes is damaged or from another version")]
pub struct FormatError;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryFile {
    format: u32,
    next_host: u16,
    nodes: Vec<NodeFile>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NodeFile {
    alias: String,
    node_key_sha256: String,
    relay_address: String,
    host: Ipv4Addr,
    apps: Vec<AppFile>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AppFile {
    app: String,
    port: u16,
}

pub(super) fn encode(registry: &Registry) -> Vec<u8> {
    let file = RegistryFile {
        format: FORMAT,
        next_host: registry.next_host,
        nodes: registry.nodes.iter().map(node_file).collect(),
    };
    serde_json::to_vec_pretty(&file).expect("plain data")
}

pub(super) fn decode(bytes: &[u8]) -> Result<Registry, FormatError> {
    let file: RegistryFile = serde_json::from_slice(bytes).map_err(|_| FormatError)?;
    if file.format != FORMAT {
        return Err(FormatError);
    }
    let nodes = file.nodes.into_iter().map(node).collect::<Result<_, _>>()?;
    Registry::from_nodes(nodes, file.next_host).map_err(|_| FormatError)
}

fn node_file(node: &Node) -> NodeFile {
    NodeFile {
        alias: node.alias.to_string(),
        node_key_sha256: hex::encode(node.endpoint.node_key.as_bytes()),
        relay_address: node.endpoint.relay_address.clone(),
        host: node.host,
        apps: node
            .apps
            .iter()
            .map(|route| AppFile {
                app: route.app.to_string(),
                port: route.port,
            })
            .collect(),
    }
}

fn node(file: NodeFile) -> Result<Node, FormatError> {
    let key = hex::decode(&file.node_key_sha256).map_err(|_| FormatError)?;
    let apps = file.apps.into_iter().map(|route| {
        Ok(AppRoute {
            app: AppId::parse(&route.app).map_err(|_| FormatError)?,
            port: route.port,
        })
    });
    Ok(Node {
        alias: Alias::parse(&file.alias).map_err(|_| FormatError)?,
        endpoint: Endpoint {
            node_key: KeyDigest::try_from(key.as_slice()).map_err(|_| FormatError)?,
            relay_address: file.relay_address,
        },
        host: file.host,
        apps: apps.collect::<Result<_, _>>()?,
    })
}
