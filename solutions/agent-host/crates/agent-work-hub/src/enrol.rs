use std::io::{self, BufRead, Read as _, Write};

use hub_connector::enrolment::Enrolment;
use hub_connector::registry::StoreError;
use hub_connector::session::CallError;
use hub_protocol::enrolment::{Invite, InviteError};
use hub_transport::TransportError;
use hub_transport::channel::ChannelError;

use crate::state::{HubState, StateError};

const MAX_INVITE_CHARS: u64 = 4096;

#[derive(Debug, thiserror::Error)]
pub enum EnrolError {
    #[error(transparent)]
    State(#[from] StateError),
    #[error(transparent)]
    Invite(#[from] InviteError),
    #[error(transparent)]
    Call(CallError),
    #[error("the relay at {0} cannot be reached; the invite is not used")]
    RelayAway(String),
    #[error("a node is already enrolled in this state")]
    AlreadyEnrolled,
    #[error("the terminal cannot be read or written: {0}")]
    Terminal(#[from] io::Error),
}

pub async fn enrol(
    state: &HubState,
    input: &mut (impl BufRead + Send),
    output: &mut (impl Write + Send),
) -> Result<(), EnrolError> {
    if !state
        .registry
        .load()
        .map_err(StateError::from)?
        .nodes()
        .is_empty()
    {
        return Err(EnrolError::AlreadyEnrolled);
    }
    let mut text = String::new();
    input.take(MAX_INVITE_CHARS).read_line(&mut text)?;
    let mut invite = Invite::parse(text.trim())?;
    invite.relay_address = state.relay_address(&invite.relay_address);
    let relay = invite.relay_address.clone();
    state.create_key()?;
    let channels = state.channels()?;
    let enrolment =
        Enrolment::begin(&channels, invite, None)
            .await
            .map_err(|error| match error {
                CallError::Channel(ChannelError::Transport(TransportError::Unreachable)) => {
                    EnrolError::RelayAway(relay)
                }
                error => EnrolError::Call(error),
            })?;
    writeln!(
        output,
        "Compare this code with the node and confirm it there: {}",
        enrolment.code()
    )?;
    output.flush()?;
    let node = enrolment.enrol().await.map_err(EnrolError::Call)?;
    state
        .registry
        .update(|registry| registry.add(node.endpoint, None, &node.node_name, node.apps))
        .map_err(|error: StoreError| StateError::from(error))?;
    writeln!(output, "enrolled at {} as assistant", node.node_name)?;
    Ok(())
}
