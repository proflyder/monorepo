use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use hub_protocol::contract::NONCE_BYTES;
use hub_protocol::key::ClientId;
use hub_protocol::port::BootTime;

use crate::lock;

pub const CHALLENGE_TTL: Duration = Duration::from_secs(60);
pub const MAX_CHALLENGES: usize = 64;
pub const MAX_CHALLENGES_PER_CLIENT: usize = 8;

pub type Nonce = [u8; NONCE_BYTES];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asker {
    pub client: ClientId,
    pub connection: u64,
}

#[derive(Debug)]
struct Pending {
    asker: Asker,
    statement: Vec<u8>,
    expires: BootTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("too many open challenges")]
pub struct TooManyChallenges;

#[derive(Debug, Default)]
pub struct ChallengeBook(Mutex<HashMap<Nonce, Pending>>);

impl ChallengeBook {
    pub fn issue(
        &self,
        asker: Asker,
        nonce: Nonce,
        statement: Vec<u8>,
        now: BootTime,
    ) -> Result<(), TooManyChallenges> {
        let mut pending = lock(&self.0);
        pending.retain(|_, item| item.expires > now);
        let own = pending
            .values()
            .filter(|item| item.asker.client == asker.client)
            .count();
        if own >= MAX_CHALLENGES_PER_CLIENT || pending.len() >= MAX_CHALLENGES {
            return Err(TooManyChallenges);
        }
        pending.insert(
            nonce,
            Pending {
                asker,
                statement,
                expires: now.saturating_add(CHALLENGE_TTL),
            },
        );
        drop(pending);
        Ok(())
    }

    #[must_use]
    pub fn take(&self, asker: &Asker, nonce: &Nonce, now: BootTime) -> Option<Vec<u8>> {
        let removed = lock(&self.0).remove(nonce)?;
        (removed.asker == *asker && removed.expires > now).then_some(removed.statement)
    }

    pub fn forget_connection(&self, connection: u64) {
        lock(&self.0).retain(|_, item| item.asker.connection != connection);
    }

    pub fn forget_client(&self, client: &ClientId) {
        lock(&self.0).retain(|_, item| item.asker.client != *client);
    }

    pub fn clear(&self) {
        lock(&self.0).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asker(letter: &str, connection: u64) -> Asker {
        Asker {
            client: ClientId::parse(&letter.repeat(32)).expect("client"),
            connection,
        }
    }

    fn at(seconds: u64) -> BootTime {
        BootTime::since_boot(Duration::from_secs(seconds))
    }

    fn nonce(number: usize) -> Nonce {
        let mut nonce = [0; NONCE_BYTES];
        nonce[..8].copy_from_slice(&number.to_be_bytes());
        nonce
    }

    #[test]
    fn a_challenge_works_once() {
        let book = ChallengeBook::default();
        book.issue(asker("a", 1), nonce(1), vec![1], at(0))
            .expect("issued");
        assert_eq!(book.take(&asker("a", 1), &nonce(1), at(59)), Some(vec![1]));
        assert_eq!(book.take(&asker("a", 1), &nonce(1), at(59)), None);
    }

    #[test]
    fn a_late_or_foreign_answer_uses_the_challenge_up() {
        for (who, when) in [
            (asker("a", 1), at(60)),
            (asker("a", 2), at(1)),
            (asker("b", 1), at(1)),
        ] {
            let book = ChallengeBook::default();
            book.issue(asker("a", 1), nonce(1), vec![1], at(0))
                .expect("issued");
            assert_eq!(book.take(&who, &nonce(1), when), None);
            assert_eq!(book.take(&asker("a", 1), &nonce(1), at(1)), None);
        }
    }

    #[test]
    fn the_number_of_open_challenges_is_limited_per_client_and_in_total() {
        let book = ChallengeBook::default();
        for number in 0..MAX_CHALLENGES_PER_CLIENT {
            book.issue(asker("a", 1), nonce(number), Vec::new(), at(0))
                .expect("issued");
        }
        let next = || book.issue(asker("a", 2), nonce(500), Vec::new(), at(0));
        assert_eq!(next(), Err(TooManyChallenges));
        for (index, letter) in ["b", "c", "d", "e", "f", "g", "h"].iter().enumerate() {
            for number in 0..MAX_CHALLENGES_PER_CLIENT {
                let nonce = nonce((index + 1) * 10 + number);
                book.issue(asker(letter, 1), nonce, Vec::new(), at(0))
                    .expect("issued");
            }
        }
        assert_eq!(
            book.issue(asker("i", 1), nonce(900), Vec::new(), at(0)),
            Err(TooManyChallenges)
        );
        assert_eq!(
            book.issue(asker("i", 1), nonce(900), Vec::new(), at(60)),
            Ok(())
        );
    }

    #[test]
    fn a_closed_connection_and_a_revoked_client_lose_their_challenges() {
        let book = ChallengeBook::default();
        for (number, who) in [asker("a", 1), asker("a", 2), asker("b", 3)]
            .into_iter()
            .enumerate()
        {
            book.issue(who, nonce(number), Vec::new(), at(0))
                .expect("issued");
        }
        book.forget_connection(1);
        assert_eq!(book.take(&asker("a", 1), &nonce(0), at(1)), None);
        book.forget_client(&asker("a", 2).client);
        assert_eq!(book.take(&asker("a", 2), &nonce(1), at(1)), None);
        assert!(book.take(&asker("b", 3), &nonce(2), at(1)).is_some());
    }
}
