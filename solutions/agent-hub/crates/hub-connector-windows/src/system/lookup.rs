use std::io;
use std::net::{SocketAddrV4, TcpListener};

use hub_connector::LoopbackPeer;
use hub_connector::forward::LoopbackBinder;
use windows_owner::{process, socket};

use crate::owner::{Process, ProcessLookup};

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemProcesses;

impl ProcessLookup for SystemProcesses {
    fn process(&self, peer: LoopbackPeer) -> Option<Process> {
        process::at_the_other_end(peer.client, peer.listener).map(|found| Process {
            user_sid: found.user_sid.to_string(),
            image_path: found.image_path,
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ExclusiveBinder;

impl LoopbackBinder for ExclusiveBinder {
    fn bind(&self, address: SocketAddrV4) -> io::Result<TcpListener> {
        socket::listen(address)
    }
}
