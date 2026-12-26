use std::net::{Ipv4Addr, SocketAddrV4};

use anyhow::ensure;
use node_egress::hosts::HostName;
use serde::{Deserialize, Serialize};

const MAX_NAME: usize = 40;
const MAX_PACKAGE: usize = 255;
const KEY_DIGITS: usize = 64;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AndroidApp {
    pub package: String,
    pub signing_certificate_sha256: String,
}

#[derive(Clone, Copy, Debug)]
pub struct Connection<'a> {
    pub node: &'a str,
    pub relay_address: SocketAddrV4,
    pub relay_key: &'a str,
    pub client_relay_address: &'a str,
    pub android_app: Option<&'a AndroidApp>,
}

impl Connection<'_> {
    pub fn check(&self) -> anyhow::Result<()> {
        ensure!(
            (1..=MAX_NAME).contains(&self.node.len())
                && self
                    .node
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'),
            "node must be a short lower-case name"
        );
        let relay = self.relay_address.ip();
        ensure!(
            self.relay_address.port() > 0 && !relay.is_unspecified() && !relay.is_broadcast(),
            "relay_address is not an address and a port"
        );
        ensure!(
            is_key(self.relay_key),
            "relay_key is not 64 lower-case hexadecimal digits"
        );
        ensure!(
            is_client_address(self.client_relay_address),
            "client_relay_address is not a host and a port"
        );
        if let Some(app) = self.android_app {
            ensure!(
                is_package(&app.package) && is_key(&app.signing_certificate_sha256),
                "android_app is not a package name and a SHA-256 in lower-case hexadecimal digits"
            );
        }
        Ok(())
    }
}

fn is_key(text: &str) -> bool {
    text.len() == KEY_DIGITS
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn is_package(text: &str) -> bool {
    text.len() <= MAX_PACKAGE
        && text.contains('.')
        && text.split('.').all(|part| {
            part.starts_with(|first: char| first.is_ascii_alphabetic())
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}

fn is_client_address(text: &str) -> bool {
    text.rsplit_once(':').is_some_and(|(host, port)| {
        port.parse::<u16>().is_ok_and(|port| port > 0)
            && (HostName::parse(host).is_ok() || host.parse::<Ipv4Addr>().is_ok())
    })
}
