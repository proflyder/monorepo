use std::sync::Arc;

use tokio::io::{AsyncWriteExt as _, copy_bidirectional};
use tokio::net::TcpStream;

use super::listener::Forwarder;
use super::{Refusal, Route};
use crate::channels::RelayDialers;
use crate::owner::{LoopbackPeer, Owner, OwnerCheck};

pub(super) async fn serve<D: RelayDialers>(
    forwarder: &Forwarder<D>,
    route: &Route,
    mut local: TcpStream,
) {
    let result = connect(forwarder, route, &mut local).await;
    if let Err(refusal) = result {
        reset(&local);
        forwarder.report(route, refusal);
    }
}

async fn connect<D: RelayDialers>(
    forwarder: &Forwarder<D>,
    route: &Route,
    local: &mut TcpStream,
) -> Result<(), Refusal> {
    match owner(forwarder.owner(), local).await {
        Owner::AllowedApp => {}
        Owner::OtherApp => return Err(Refusal::ForeignProgram),
        Owner::Unknown => return Err(Refusal::UnknownProgram),
    }
    let mut opened = forwarder
        .channels()
        .open_app(&route.endpoint, &route.app)
        .await?;
    let copied = async {
        local.set_nodelay(true)?;
        local.write_all(&opened.early).await?;
        copy_bidirectional(local, &mut opened.stream).await
    };
    if copied.await.is_err() {
        reset(local);
    }
    Ok(())
}

async fn owner(check: &Arc<dyn OwnerCheck>, local: &TcpStream) -> Owner {
    let (Ok(client), Ok(listener)) = (local.peer_addr(), local.local_addr()) else {
        return Owner::Unknown;
    };
    let check = check.clone();
    tokio::task::spawn_blocking(move || check.owner(LoopbackPeer { client, listener }))
        .await
        .unwrap_or(Owner::Unknown)
}

pub(super) fn reset(local: &TcpStream) {
    if let Err(error) = local.set_zero_linger() {
        tracing::debug!(%error, "a local connection could not be reset");
    }
}
