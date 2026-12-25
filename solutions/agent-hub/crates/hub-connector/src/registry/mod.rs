mod file;
mod store;

pub use file::FormatError;
pub use store::{RegistryStore, StoreError};

use std::collections::HashSet;
use std::fmt;
use std::net::{Ipv4Addr, SocketAddrV4};

use hub_protocol::contract::{MAX_LIST_ENTRIES, MAX_RELAY_ADDRESS_CHARS};
use hub_protocol::key::{AppId, KeyDigest};

use crate::channels::Endpoint;

pub const MAX_NODES: usize = 64;
const FIRST_PORT: u16 = 41_000;
const MIN_PORT: u16 = 1024;
const FIRST_HOST: u16 = 2;
const LAST_HOST: u16 = 0xfffe;
const MAX_ALIAS_BASE: usize = 28;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("an alias is 1 to 32 characters of a-z, 0-9 and inner hyphens")]
    Alias,
    #[error("another node already has this alias")]
    AliasTaken,
    #[error("this node is already enrolled")]
    AlreadyEnrolled,
    #[error("there is no node with this alias")]
    UnknownNode,
    #[error("the node has no such application")]
    UnknownApp,
    #[error("a port is a free number of this node from 1024 to 65535")]
    Port,
    #[error("the list of nodes is full")]
    Full,
    #[error("the entry is not valid")]
    Invalid,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Alias(AppId);

impl Alias {
    pub fn parse(text: &str) -> Result<Self, RegistryError> {
        AppId::parse(text)
            .map(Self)
            .map_err(|_| RegistryError::Alias)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    fn from_name(name: &str) -> Self {
        let label: String = name
            .to_ascii_lowercase()
            .chars()
            .map(|letter| match letter {
                'a'..='z' | '0'..='9' => letter,
                _ => '-',
            })
            .take(MAX_ALIAS_BASE)
            .collect();
        Self::parse(label.trim_matches('-'))
            .unwrap_or_else(|_| Self::parse("node").expect("a valid label"))
    }
}

impl fmt::Display for Alias {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRoute {
    pub app: AppId,
    pub port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub alias: Alias,
    pub endpoint: Endpoint,
    pub host: Ipv4Addr,
    pub apps: Vec<AppRoute>,
}

impl Node {
    #[must_use]
    pub fn address(&self, app: &AppId) -> Option<SocketAddrV4> {
        self.apps
            .iter()
            .find(|route| route.app == *app)
            .map(|route| SocketAddrV4::new(self.host, route.port))
    }

    fn add_app(&mut self, app: AppId) -> Result<bool, RegistryError> {
        if self.address(&app).is_some() {
            return Ok(false);
        }
        if self.apps.len() >= MAX_LIST_ENTRIES {
            return Err(RegistryError::Full);
        }
        let port = (FIRST_PORT..)
            .find(|port| self.is_free(*port))
            .ok_or(RegistryError::Port)?;
        self.apps.push(AppRoute { app, port });
        Ok(true)
    }

    fn is_free(&self, port: u16) -> bool {
        self.apps.iter().all(|route| route.port != port)
    }

    fn is_valid(&self) -> bool {
        let address = &self.endpoint.relay_address;
        let apps: HashSet<_> = self.apps.iter().map(|route| &route.app).collect();
        let ports: HashSet<_> = self.apps.iter().map(|route| route.port).collect();
        host_number(self.host).is_some()
            && (1..=MAX_RELAY_ADDRESS_CHARS).contains(&address.len())
            && address.bytes().all(|byte| byte.is_ascii_graphic())
            && self.apps.len() <= MAX_LIST_ENTRIES
            && apps.len() == self.apps.len()
            && ports.len() == self.apps.len()
            && ports.iter().all(|port| *port >= MIN_PORT)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registry {
    next_host: u16,
    nodes: Vec<Node>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            next_host: FIRST_HOST,
            nodes: Vec::new(),
        }
    }
}

impl Registry {
    pub fn from_nodes(nodes: Vec<Node>, next_host: u16) -> Result<Self, RegistryError> {
        let count = nodes.len();
        let aliases: HashSet<_> = nodes.iter().map(|node| &node.alias).collect();
        let keys: HashSet<_> = nodes.iter().map(|node| node.endpoint.node_key).collect();
        let hosts: HashSet<_> = nodes.iter().map(|node| node.host).collect();
        let unique = [aliases.len(), keys.len(), hosts.len()] == [count; 3];
        let given = |node: &Node| host_number(node.host).is_some_and(|number| number < next_host);
        let fresh = next_host >= FIRST_HOST && nodes.iter().all(given);
        if count > MAX_NODES || !unique || !fresh || !nodes.iter().all(Node::is_valid) {
            return Err(RegistryError::Invalid);
        }
        Ok(Self { next_host, nodes })
    }

    #[must_use]
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn node(&self, alias: &Alias) -> Result<&Node, RegistryError> {
        self.nodes
            .iter()
            .find(|node| node.alias == *alias)
            .ok_or(RegistryError::UnknownNode)
    }

    fn node_mut(&mut self, alias: &Alias) -> Result<&mut Node, RegistryError> {
        self.nodes
            .iter_mut()
            .find(|node| node.alias == *alias)
            .ok_or(RegistryError::UnknownNode)
    }

    pub fn check_new(&self, key: KeyDigest, alias: Option<&Alias>) -> Result<(), RegistryError> {
        if self.nodes.iter().any(|node| node.endpoint.node_key == key) {
            return Err(RegistryError::AlreadyEnrolled);
        }
        if alias.is_some_and(|alias| self.node(alias).is_ok()) {
            return Err(RegistryError::AliasTaken);
        }
        if self.nodes.len() >= MAX_NODES || self.next_host > LAST_HOST {
            return Err(RegistryError::Full);
        }
        Ok(())
    }

    pub fn add(
        &mut self,
        endpoint: Endpoint,
        alias: Option<Alias>,
        node_name: &str,
        apps: Vec<AppId>,
    ) -> Result<Alias, RegistryError> {
        self.check_new(endpoint.node_key, alias.as_ref())?;
        let alias = alias.unwrap_or_else(|| self.free_alias(node_name));
        let mut node = Node {
            alias: alias.clone(),
            endpoint,
            host: host_address(self.next_host),
            apps: Vec::new(),
        };
        for app in apps {
            node.add_app(app)?;
        }
        if !node.is_valid() {
            return Err(RegistryError::Invalid);
        }
        self.next_host += 1;
        self.nodes.push(node);
        Ok(alias)
    }

    fn free_alias(&self, node_name: &str) -> Alias {
        let base = Alias::from_name(node_name);
        let numbered = (2..).filter_map(|number| Alias::parse(&format!("{base}-{number}")).ok());
        std::iter::once(base.clone())
            .chain(numbered)
            .find(|alias| self.node(alias).is_err())
            .expect("fewer nodes than numbers")
    }

    pub fn remove(&mut self, alias: &Alias) -> Result<(), RegistryError> {
        self.node(alias)?;
        self.nodes.retain(|node| node.alias != *alias);
        Ok(())
    }

    pub fn add_apps(
        &mut self,
        alias: &Alias,
        apps: impl IntoIterator<Item = AppId>,
    ) -> Result<bool, RegistryError> {
        let node = self.node_mut(alias)?;
        let mut added = false;
        for app in apps {
            added |= node.add_app(app)?;
        }
        Ok(added)
    }

    pub fn set_port(&mut self, alias: &Alias, app: &AppId, port: u16) -> Result<(), RegistryError> {
        let node = self.node_mut(alias)?;
        let taken = node
            .apps
            .iter()
            .any(|route| route.port == port && route.app != *app);
        if port < MIN_PORT || taken {
            return Err(RegistryError::Port);
        }
        node.apps
            .iter_mut()
            .find(|route| route.app == *app)
            .ok_or(RegistryError::UnknownApp)?
            .port = port;
        Ok(())
    }
}

fn host_address(number: u16) -> Ipv4Addr {
    let [high, low] = number.to_be_bytes();
    Ipv4Addr::new(127, 0, high, low)
}

fn host_number(host: Ipv4Addr) -> Option<u16> {
    let [_, _, high, low] = host.octets();
    let number = u16::from_be_bytes([high, low]);
    let is_node_host = (FIRST_HOST..=LAST_HOST).contains(&number) && host_address(number) == host;
    is_node_host.then_some(number)
}

#[cfg(test)]
mod tests;
