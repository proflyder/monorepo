use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use super::sanitize::normalize_utterance;

const MIN_GLUED_REST: usize = 3;
const EDGE_PUNCTUATION: &[char] = &[
    '.', ',', '!', '?', '…', ';', ':', '"', '«', '»', '-', '–', '—',
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    WakeWord,
    Vocabulary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    WakeWord,
    Any,
}

impl Permission {
    const fn covers(self, kind: Kind) -> bool {
        matches!((self, kind), (Self::Any, _) | (_, Kind::WakeWord))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WakeWord {
    pub words: BTreeSet<String>,
    pub prefixes: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairTable {
    pub language: String,
    pub agent: String,
    pub max_words: usize,
    pub wake_word: WakeWord,
    pub vocabulary: BTreeMap<String, String>,
    pub intents: BTreeMap<String, Permission>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub text: String,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub intent: String,
    pub custom: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict<'a> {
    Run(&'a Candidate),
    NoMatch,
    NotAllowed,
    Ambiguous,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RepairTableError {
    #[error("command repair: {0}")]
    Parse(String),
    #[error("command repair: {0:?} is not a normalised word")]
    Word(String),
    #[error("command repair: {0} is empty")]
    Empty(&'static str),
}

impl RepairTable {
    pub fn parse(text: &str) -> Result<Self, RepairTableError> {
        let table: Self = serde_saphyr::from_str(text)
            .map_err(|error| RepairTableError::Parse(error.to_string()))?;
        table.validate()?;
        Ok(table)
    }

    fn validate(&self) -> Result<(), RepairTableError> {
        for (name, value) in [("language", &self.language), ("agent", &self.agent)] {
            if value.trim().is_empty() {
                return Err(RepairTableError::Empty(name));
            }
        }
        let listed = self.wake_word.words.iter().chain(&self.wake_word.prefixes);
        let replaced = self.vocabulary.iter().flat_map(|(from, to)| [from, to]);
        listed
            .chain(replaced)
            .find(|word| words(word) != [word.as_str()])
            .map_or(Ok(()), |word| Err(RepairTableError::Word(word.clone())))
    }

    #[must_use]
    pub fn candidates(&self, text: &str) -> Vec<Candidate> {
        let heard = words(text);
        if heard.is_empty() || heard.len() > self.max_words {
            return Vec::new();
        }
        let stripped = self.without_wake_word(&heard);
        let exact = stripped.iter().map(|words| (words.clone(), Kind::WakeWord));
        let replaced = std::iter::once(&heard)
            .chain(&stripped)
            .filter_map(|words| self.with_vocabulary(words))
            .map(|words| (words, Kind::Vocabulary));
        let mut found: Vec<Candidate> = Vec::new();
        for (words, kind) in exact.chain(replaced) {
            let text = words.join(" ");
            if found.iter().all(|candidate| candidate.text != text) {
                found.push(Candidate { text, kind });
            }
        }
        found
    }

    fn without_wake_word(&self, heard: &[String]) -> Vec<Vec<String>> {
        let Some((first, rest)) = heard.split_first() else {
            return Vec::new();
        };
        if self.wake_word.words.contains(first) {
            return (!rest.is_empty())
                .then(|| rest.to_vec())
                .into_iter()
                .collect();
        }
        let mut glued: Vec<&str> = self
            .wake_word
            .prefixes
            .iter()
            .filter_map(|prefix| first.strip_prefix(prefix.as_str()))
            .filter(|word| word.chars().count() >= MIN_GLUED_REST)
            .collect();
        glued.sort_by_key(|word| word.len());
        glued
            .into_iter()
            .map(|word| {
                std::iter::once(word.to_owned())
                    .chain(rest.iter().cloned())
                    .collect()
            })
            .collect()
    }

    fn with_vocabulary(&self, heard: &[String]) -> Option<Vec<String>> {
        heard
            .iter()
            .any(|word| self.vocabulary.contains_key(word))
            .then(|| {
                heard
                    .iter()
                    .map(|word| self.vocabulary.get(word).unwrap_or(word).clone())
                    .collect()
            })
    }

    #[must_use]
    pub fn choose<'a>(
        &self,
        candidates: &'a [Candidate],
        matches: &[Option<Match>],
    ) -> Verdict<'a> {
        let custom: Vec<(&Candidate, &str)> = candidates
            .iter()
            .zip(matches)
            .filter_map(|(candidate, found)| Some((candidate, found.as_ref()?)))
            .filter(|(_, found)| found.custom)
            .map(|(candidate, found)| (candidate, found.intent.as_str()))
            .collect();
        let Some((_, intent)) = custom.first() else {
            return Verdict::NoMatch;
        };
        if custom.iter().any(|(_, other)| other != intent) {
            return Verdict::Ambiguous;
        }
        let Some(permission) = self.intents.get(*intent) else {
            return Verdict::NotAllowed;
        };
        custom
            .iter()
            .find(|(candidate, _)| permission.covers(candidate.kind))
            .map_or(Verdict::NotAllowed, |(candidate, _)| {
                Verdict::Run(candidate)
            })
    }
}

fn words(text: &str) -> Vec<String> {
    normalize_utterance(text)
        .split(' ')
        .map(|word| word.trim_matches(EDGE_PUNCTUATION))
        .filter(|word| !word.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::{Candidate, Kind, Match, RepairTable, RepairTableError, Verdict};

    const TABLE: &str = include_str!("../../../../testdata/repair/table.yaml");
    const CASES: &str = include_str!("../../../../testdata/repair/cases.yaml");

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Case {
        heard: String,
        candidates: Vec<Candidate>,
        #[serde(rename = "intent")]
        _intent: Option<String>,
    }

    fn table() -> RepairTable {
        RepairTable::parse(TABLE).expect("table")
    }

    #[test]
    fn every_heard_text_gives_the_listed_candidates() {
        let table = table();
        let cases: Vec<Case> = serde_saphyr::from_str(CASES).expect("cases");
        for case in cases {
            assert_eq!(
                table.candidates(&case.heard),
                case.candidates,
                "{}",
                case.heard
            );
        }
    }

    #[test]
    fn case_and_punctuation_do_not_matter() {
        let expected = vec![Candidate {
            text: "выключи лампу".to_owned(),
            kind: Kind::WakeWord,
        }];
        assert_eq!(table().candidates(" Карда, выключи — лампу! "), expected);
    }

    #[test]
    fn long_text_is_free_speech() {
        let table = table();
        let words = |count: usize| format!("карда{}", " раз".repeat(count - 1));
        assert_eq!(table.candidates(&words(table.max_words)).len(), 1);
        assert!(table.candidates(&words(table.max_words + 1)).is_empty());
    }

    fn found(intent: &str, custom: bool) -> Option<Match> {
        Some(Match {
            intent: intent.to_owned(),
            custom,
        })
    }

    #[test]
    fn only_one_permitted_custom_intent_runs() {
        let table = table();
        let candidates = [Kind::WakeWord, Kind::Vocabulary].map(|kind| Candidate {
            text: format!("{kind:?}"),
            kind,
        });
        let [exact, replaced] = &candidates;
        for (matches, verdict) in [
            ([None, None], Verdict::NoMatch),
            ([found("HassTurnOff", false), None], Verdict::NoMatch),
            ([found("StationNoteAdd", true), None], Verdict::NotAllowed),
            ([found("KompOff", true), None], Verdict::Run(exact)),
            ([None, found("KompOff", true)], Verdict::NotAllowed),
            ([None, found("KompUnlock", true)], Verdict::NotAllowed),
            ([None, found("KompOn", true)], Verdict::Run(replaced)),
            (
                [found("HassTurnOn", false), found("KompOn", true)],
                Verdict::Run(replaced),
            ),
            (
                [found("KompLock", true), found("KompOn", true)],
                Verdict::Ambiguous,
            ),
        ] {
            assert_eq!(table.choose(&candidates, &matches), verdict, "{matches:?}");
        }
    }

    #[test]
    fn a_table_with_an_unusable_word_is_rejected() {
        for (from, to) in [
            ("камп: комп", "Камп: комп"),
            ("камп: комп", "камп: мой комп"),
            ("камп: комп", "камп: \"\""),
        ] {
            assert!(
                matches!(
                    RepairTable::parse(&TABLE.replacen(from, to, 1)),
                    Err(RepairTableError::Word(_))
                ),
                "{to}"
            );
        }
        assert_eq!(
            RepairTable::parse(&TABLE.replacen("language: ru", "language: \"\"", 1)),
            Err(RepairTableError::Empty("language"))
        );
        assert!(matches!(
            RepairTable::parse("language: ru"),
            Err(RepairTableError::Parse(_))
        ));
    }
}
