use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_protocol::channel::Role;
use hub_protocol::contract::ENROLMENT_SECRET_BYTES;
use hub_protocol::key::{AppId, ClientId};
use hub_protocol::port::BootTime;
use subtle::ConstantTimeEq as _;
use tokio::sync::oneshot;

use crate::lock;

pub const INVITE_TTL: Duration = Duration::from_secs(300);
const MAX_WRONG_SECRETS: u32 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewClient {
    pub name: String,
    pub role: Role,
    pub apps: BTreeSet<AppId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    Enrol(NewClient),
    ReplaceApprovalKey(ClientId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invitation {
    pub purpose: Purpose,
    pub require_attestation: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DeskError {
    #[error("another enrolment is open")]
    Busy,
    #[error("the enrolment ended")]
    Ended,
    #[error("too many attempts with a wrong secret")]
    WrongSecrets,
    #[error("a key of the device is missing, unsuitable or already in use")]
    Keys,
    #[error("the key attestation is missing or does not hold")]
    Attestation,
    #[error("the enrolment could not be stored")]
    NotStored,
}

pub type Outcome = Result<ClientId, DeskError>;

#[derive(Debug)]
pub struct Candidate {
    pub client: ClientId,
    pub code: String,
    pub attested: bool,
    pub confirm: oneshot::Sender<oneshot::Sender<Outcome>>,
}

type Presenter = oneshot::Sender<Result<Candidate, DeskError>>;

struct Open {
    number: u64,
    invitation: Invitation,
    secret: [u8; ENROLMENT_SECRET_BYTES],
    expires: BootTime,
    wrong_secrets: u32,
    presenter: Option<Presenter>,
}

#[derive(Default)]
struct State {
    last: u64,
    open: Option<Open>,
}

#[derive(Default)]
pub struct Desk(Mutex<State>);

pub struct Ticket {
    desk: Arc<Desk>,
    number: u64,
    pub candidate: oneshot::Receiver<Result<Candidate, DeskError>>,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.desk.close(self.number);
    }
}

pub struct Claim {
    pub number: u64,
    pub invitation: Invitation,
    pub expires: BootTime,
    presenter: Presenter,
}

impl std::fmt::Debug for Claim {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Claim")
            .field("number", &self.number)
            .finish_non_exhaustive()
    }
}

impl Claim {
    pub fn present(self, candidate: Result<Candidate, DeskError>) -> bool {
        self.presenter.send(candidate).is_ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimError {
    Closed,
    WrongSecret,
}

impl Desk {
    pub fn open(
        self: &Arc<Self>,
        invitation: Invitation,
        secret: [u8; ENROLMENT_SECRET_BYTES],
        now: BootTime,
    ) -> Result<Ticket, DeskError> {
        let mut state = lock(&self.0);
        if state.open.as_ref().is_some_and(|open| open.expires > now) {
            return Err(DeskError::Busy);
        }
        let (presenter, candidate) = oneshot::channel();
        state.last += 1;
        let number = state.last;
        state.open = Some(Open {
            number,
            invitation,
            secret,
            expires: now.saturating_add(INVITE_TTL),
            wrong_secrets: 0,
            presenter: Some(presenter),
        });
        drop(state);
        Ok(Ticket {
            desk: self.clone(),
            number,
            candidate,
        })
    }

    pub fn claim(&self, secret: &[u8], now: BootTime) -> Result<Claim, ClaimError> {
        let mut state = lock(&self.0);
        let open = state
            .open
            .as_mut()
            .filter(|open| open.expires > now && open.presenter.is_some())
            .ok_or(ClaimError::Closed)?;
        if !bool::from(open.secret.ct_eq(secret)) {
            open.wrong_secrets += 1;
            if open.wrong_secrets >= MAX_WRONG_SECRETS
                && let Some(presenter) = open.presenter.take()
            {
                let _ = presenter.send(Err(DeskError::WrongSecrets));
            }
            return Err(ClaimError::WrongSecret);
        }
        let presenter = open.presenter.take().ok_or(ClaimError::Closed)?;
        let claim = Claim {
            number: open.number,
            invitation: open.invitation.clone(),
            expires: open.expires,
            presenter,
        };
        drop(state);
        Ok(claim)
    }

    #[must_use]
    pub fn is_open(&self, number: u64, now: BootTime) -> bool {
        lock(&self.0)
            .open
            .as_ref()
            .is_some_and(|open| open.number == number && open.expires > now)
    }

    pub fn cancel(&self) {
        lock(&self.0).open = None;
    }

    pub fn expire(&self, now: BootTime) {
        let mut state = lock(&self.0);
        if state.open.as_ref().is_some_and(|open| open.expires <= now) {
            state.open = None;
        }
    }

    fn close(&self, number: u64) {
        let mut state = lock(&self.0);
        if state
            .open
            .as_ref()
            .is_some_and(|open| open.number == number)
        {
            state.open = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: [u8; ENROLMENT_SECRET_BYTES] = [7; ENROLMENT_SECRET_BYTES];

    fn at(seconds: u64) -> BootTime {
        BootTime::since_boot(Duration::from_secs(seconds))
    }

    fn invitation() -> Invitation {
        Invitation {
            purpose: Purpose::ReplaceApprovalKey(ClientId::parse(&"a".repeat(32)).expect("client")),
            require_attestation: true,
        }
    }

    fn open(desk: &Arc<Desk>) -> Ticket {
        desk.open(invitation(), SECRET, at(0)).expect("open")
    }

    #[test]
    fn a_secret_works_once_and_not_after_five_minutes() {
        let desk = Arc::new(Desk::default());
        let ticket = open(&desk);
        assert_eq!(
            desk.open(invitation(), SECRET, at(1)).err(),
            Some(DeskError::Busy)
        );
        let Ok(claim) = desk.claim(&SECRET, at(299)) else {
            panic!("not claimed");
        };
        assert_eq!(desk.claim(&SECRET, at(299)).err(), Some(ClaimError::Closed));
        assert!(desk.is_open(claim.number, at(299)));
        drop(ticket);
        assert!(!desk.is_open(claim.number, at(299)));

        let _ticket = open(&desk);
        assert_eq!(desk.claim(&SECRET, at(300)).err(), Some(ClaimError::Closed));
    }

    #[test]
    fn five_wrong_secrets_end_the_enrolment() {
        let desk = Arc::new(Desk::default());
        let mut ticket = open(&desk);
        for length in [0, 15, 16, 17, 16] {
            assert_eq!(
                desk.claim(&vec![0; length], at(1)).err(),
                Some(ClaimError::WrongSecret)
            );
        }
        assert_eq!(desk.claim(&SECRET, at(1)).err(), Some(ClaimError::Closed));
        assert_eq!(
            ticket.candidate.try_recv().ok().and_then(Result::err),
            Some(DeskError::WrongSecrets)
        );
    }

    #[test]
    fn an_abandoned_ticket_frees_the_desk() {
        let desk = Arc::new(Desk::default());
        drop(open(&desk));
        assert_eq!(desk.claim(&SECRET, at(1)).err(), Some(ClaimError::Closed));
        let ticket = open(&desk);
        desk.cancel();
        let _next = open(&desk);
        drop(ticket);
        assert!(desk.claim(&SECRET, at(1)).is_ok());
    }
}
