use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::domain::cancel::CancelGuard;
use crate::domain::repair::{Candidate, Match, RepairTable, Verdict};
use crate::domain::routing::SPEECH_GATEWAY_UNKNOWN;
use crate::domain::sanitize::{ensure_not_question, sanitize_text, trim_space};

pub type Answer<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conversed {
    Answered(String),
    NotExecuted,
    Unknown,
}

pub trait CommandAgent: Send + Sync {
    fn recognize<'a>(
        &'a self,
        sentences: Vec<&'a str>,
        language: &'a str,
    ) -> Answer<'a, Option<Vec<Option<Match>>>>;

    fn converse<'a>(
        &'a self,
        text: &'a str,
        language: &'a str,
        agent: &'a str,
    ) -> Answer<'a, Conversed>;
}

pub struct CommandRepair {
    table: RepairTable,
    agent: Arc<dyn CommandAgent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repaired {
    pub outcome: &'static str,
    pub speech: Option<String>,
}

impl Repaired {
    const fn forward(outcome: &'static str) -> Self {
        Self {
            outcome,
            speech: None,
        }
    }

    fn handled(outcome: &'static str, speech: impl Into<String>) -> Self {
        Self {
            outcome,
            speech: Some(speech.into()),
        }
    }
}

impl CommandRepair {
    #[must_use]
    pub fn new(table: RepairTable, agent: Arc<dyn CommandAgent>) -> Self {
        Self { table, agent }
    }

    pub async fn repair(&self, text: &str, cancel: &CancelGuard) -> Option<Repaired> {
        let candidates = self.table.candidates(text);
        if candidates.is_empty() {
            return None;
        }
        if candidates
            .iter()
            .any(|candidate| cancel.matches(&candidate.text).is_some())
        {
            return Some(Repaired::handled("cancelled", ""));
        }
        Some(self.run(&candidates).await)
    }

    async fn run(&self, candidates: &[Candidate]) -> Repaired {
        let language = &self.table.language;
        let sentences = candidates.iter().map(|item| item.text.as_str()).collect();
        let Some(matches) = self.agent.recognize(sentences, language).await else {
            return Repaired::forward("recognize_failed");
        };
        let candidate = match self.table.choose(candidates, &matches) {
            Verdict::Run(candidate) => candidate,
            Verdict::NoMatch => return Repaired::forward("no_match"),
            Verdict::NotAllowed => return Repaired::forward("not_allowed"),
            Verdict::Ambiguous => return Repaired::forward("ambiguous"),
        };
        match self
            .agent
            .converse(&candidate.text, language, &self.table.agent)
            .await
        {
            Conversed::Answered(speech) => Repaired::handled("answered", spoken(&speech)),
            Conversed::NotExecuted => Repaired::forward("not_executed"),
            Conversed::Unknown => Repaired::handled("unknown", SPEECH_GATEWAY_UNKNOWN),
        }
    }
}

fn spoken(speech: &str) -> String {
    let speech = sanitize_text(speech);
    if trim_space(&speech).is_empty() {
        return String::new();
    }
    ensure_not_question(&speech, "")
}

#[cfg(test)]
pub mod testing {
    use std::sync::Mutex;

    use super::{Answer, CommandAgent, Conversed};
    use crate::domain::repair::Match;

    pub struct FakeAgent {
        pub commands: Vec<(&'static str, &'static str)>,
        pub recognizes: bool,
        pub result: Conversed,
        pub recognized: Mutex<usize>,
        pub ran: Mutex<Vec<String>>,
    }

    impl FakeAgent {
        pub fn new(commands: &[(&'static str, &'static str)], result: Conversed) -> Self {
            Self {
                commands: commands.to_vec(),
                recognizes: true,
                result,
                recognized: Mutex::new(0),
                ran: Mutex::new(Vec::new()),
            }
        }
    }

    impl CommandAgent for FakeAgent {
        fn recognize<'a>(
            &'a self,
            sentences: Vec<&'a str>,
            _language: &'a str,
        ) -> Answer<'a, Option<Vec<Option<Match>>>> {
            *self.recognized.lock().expect("lock") += 1;
            let matches = sentences
                .iter()
                .map(|sentence| {
                    self.commands
                        .iter()
                        .find(|(command, _)| command == sentence)
                        .map(|(_, intent)| Match {
                            intent: (*intent).to_owned(),
                            custom: !intent.starts_with("Hass"),
                        })
                })
                .collect();
            let answer = self.recognizes.then_some(matches);
            Box::pin(async move { answer })
        }

        fn converse<'a>(
            &'a self,
            text: &'a str,
            _language: &'a str,
            _agent: &'a str,
        ) -> Answer<'a, Conversed> {
            self.ran.lock().expect("lock").push(text.to_owned());
            let result = self.result.clone();
            Box::pin(async move { result })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::spoken;

    #[test]
    fn an_answer_never_keeps_the_microphone_open() {
        assert_eq!(spoken("Включаю лампу"), "Включаю лампу.");
        assert_eq!(spoken("Готово?"), "Готово.");
        assert_eq!(spoken("  "), "");
    }
}
