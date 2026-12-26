use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quiet {
    pub shortest_turn: Duration,
    pub answered_within: Duration,
}

impl Default for Quiet {
    fn default() -> Self {
        Self {
            shortest_turn: Duration::from_secs(30),
            answered_within: Duration::from_secs(15),
        }
    }
}
