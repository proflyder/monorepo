use pulsar_audio::endpoint::{EndOfSpeech, EndpointPrior};
use pulsar_metrics::{EndedBy, RunKind};
use tracing::info;

pub const WAKE_LEVEL_VALID_MS: i64 = 10 * 60_000;

pub enum RunStart<'a> {
    Wake {
        phrase: &'a str,
        preroll: &'a [i16],
        live: &'a [i16],
        prior: Option<EndpointPrior>,
    },
    Followup,
    Conversation,
    Button,
}

impl RunStart<'_> {
    pub fn kind(&self) -> RunKind {
        match self {
            Self::Wake { .. } => RunKind::Wake,
            Self::Followup => RunKind::Followup,
            Self::Conversation => RunKind::Conversation,
            Self::Button => RunKind::Button,
        }
    }

    pub fn explicit(&self) -> bool {
        matches!(self, Self::Wake { .. } | Self::Button)
    }

    pub fn phrase(&self) -> &str {
        match self {
            Self::Wake { phrase, .. } => phrase,
            _ => "",
        }
    }

    pub fn recorded(&self) -> [&[i16]; 2] {
        match self {
            Self::Wake { preroll, live, .. } => [preroll, live],
            _ => [&[], &[]],
        }
    }

    pub fn prior(&self) -> Option<EndpointPrior> {
        match self {
            Self::Wake { prior, .. } => *prior,
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct WakeLevel(Option<(i64, EndpointPrior)>);

impl WakeLevel {
    pub fn remember(&mut self, now: i64, prior: Option<EndpointPrior>) {
        if let Some(prior) = prior {
            self.0 = Some((now, prior));
        }
    }

    pub fn recent(&self, now: i64) -> Option<EndpointPrior> {
        self.0
            .filter(|(at, _)| now - at <= WAKE_LEVEL_VALID_MS)
            .map(|(_, prior)| prior)
    }

    pub fn forget(&mut self) {
        self.0 = None;
    }
}

pub fn log_end(run: RunKind, by: Option<EndedBy>, gate: &EndOfSpeech) {
    let heard = gate.heard();
    let last_voice = heard
        .since_voice_ms
        .map_or_else(|| "not heard".to_owned(), |ms| format!("{ms} ms ago"));
    let reference = heard
        .reference_db
        .map_or_else(|| "none".to_owned(), |db| format!("{db:.1} dB"));
    info!(
        "listening ended by {}, run {}, last voice {last_voice}, reference {reference}, noise {:.1} dB",
        by.map_or("abort", EndedBy::label),
        run.label(),
        heard.noise_db
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wake_level_is_kept_for_ten_minutes() {
        let prior = EndpointPrior {
            noise_db: -60.0,
            speech_db: -20.0,
        };
        let mut level = WakeLevel::default();
        assert_eq!(level.recent(0), None);
        level.remember(1_000, Some(prior));
        level.remember(2_000, None);
        assert_eq!(level.recent(1_000 + WAKE_LEVEL_VALID_MS), Some(prior));
        assert_eq!(level.recent(1_001 + WAKE_LEVEL_VALID_MS), None);
        level.forget();
        assert_eq!(level.recent(1_000), None);
    }
}
