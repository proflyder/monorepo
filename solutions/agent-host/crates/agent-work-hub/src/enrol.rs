use std::io::{self, BufRead, Read as _, Write};

use hub_connector::enrolment::Enrolment;
use hub_connector::registry::StoreError;
use hub_connector::session::CallError;
use hub_protocol::enrolment::{Invite, InviteError};

use crate::state::{HubState, StateError};

const MAX_INVITE_CHARS: u64 = 4096;

#[derive(Debug, thiserror::Error)]
pub enum EnrolError {
    #[error(transparent)]
    State(#[from] StateError),
    #[error(transparent)]
    Invite(#[from] InviteError),
    #[error(transparent)]
    Call(#[from] CallError),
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
    let invite = Invite::parse(text.trim())?;
    state.create_key()?;
    let channels = state.channels()?;
    let enrolment = Enrolment::begin(&channels, invite, None).await?;
    writeln!(
        output,
        "Compare this code with the node and confirm it there: {}",
        enrolment.code()
    )?;
    output.flush()?;
    let node = enrolment.enrol().await?;
    state
        .registry
        .update(|registry| registry.add(node.endpoint, None, &node.node_name, node.apps))
        .map_err(|error: StoreError| StateError::from(error))?;
    writeln!(output, "enrolled at {} as assistant", node.node_name)?;
    Ok(())
}
