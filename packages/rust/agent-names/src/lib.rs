mod offer;
mod spoken;

use std::collections::BTreeMap;

use serde::Deserialize;

pub use offer::{Chosen, NotOffered, Offer, Wish};
pub use spoken::{Match, best_match, normalize};

pub const MAX_PROMPT_BYTES: usize = 12 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct TargetEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct AgentEntry {
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct AgentNames {
    #[serde(default)]
    pub targets: Vec<TargetEntry>,
    #[serde(default)]
    pub agents: Vec<AgentEntry>,
    #[serde(default)]
    pub efforts: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub prompt_rules: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptTooLong;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Project<'a> {
    pub id: &'a str,
    pub name: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub ambiguous: bool,
    pub available: Vec<String>,
}

impl TargetEntry {
    #[must_use]
    pub fn names(&self, project: Project<'_>) -> bool {
        project.id.trim() == self.id || normalize(project.name) == normalize(&self.id)
    }
}

impl AgentNames {
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        let mut file: Self =
            serde_saphyr::from_slice(data).map_err(|error| format!("agent names: {error}"))?;
        if file.targets.is_empty() {
            return Err("agent names: at least one target is required".to_owned());
        }
        file.prompt_rules = file.prompt_rules.trim().to_owned();
        for entry in &mut file.targets {
            entry.id = entry.id.trim().to_owned();
            if entry.id.is_empty() {
                return Err("agent names: a target needs an id".to_owned());
            }
        }
        for agent in &mut file.agents {
            agent.provider = agent.provider.trim().to_owned();
            agent.model = trimmed(agent.model.take());
            if agent.provider.is_empty() {
                return Err("agent names: an agent needs a provider".to_owned());
            }
        }
        check_aliases(
            file.targets
                .iter_mut()
                .map(|entry| (entry.id.clone(), &mut entry.aliases)),
        )?;
        check_aliases(file.agents.iter_mut().map(|agent| {
            let label = agent.model.as_ref().unwrap_or(&agent.provider).clone();
            (label, &mut agent.aliases)
        }))?;
        check_aliases(
            file.efforts
                .iter_mut()
                .map(|(level, aliases)| (level.clone(), aliases)),
        )?;
        Ok(file)
    }

    pub fn worker_prompt(&self, task: &str) -> Result<String, PromptTooLong> {
        let prompt = if self.prompt_rules.is_empty() || task.contains(&self.prompt_rules) {
            task.to_owned()
        } else {
            format!("{task}\n\n{}", self.prompt_rules)
        };
        if prompt.len() > MAX_PROMPT_BYTES {
            return Err(PromptTooLong);
        }
        Ok(prompt)
    }

    pub fn project(&self, live: &[Project<'_>], spoken: &str) -> Result<usize, Refusal> {
        if let Some(index) = live.iter().position(|project| project.id == spoken.trim()) {
            return Ok(index);
        }
        let named = live
            .iter()
            .enumerate()
            .map(|(index, project)| (index, project.name));
        let aliased = live.iter().enumerate().flat_map(|(index, project)| {
            self.targets
                .iter()
                .find(|entry| entry.names(*project))
                .into_iter()
                .flat_map(move |entry| {
                    entry
                        .aliases
                        .iter()
                        .map(move |alias| (index, alias.as_str()))
                })
        });
        let absent = self
            .targets
            .iter()
            .enumerate()
            .filter(|(_, entry)| !live.iter().any(|project| entry.names(*project)))
            .flat_map(|(index, entry)| {
                entry
                    .aliases
                    .iter()
                    .map(move |alias| (live.len() + index, alias.as_str()))
            });
        match best_match(spoken, named.chain(aliased).chain(absent)) {
            Match::One(index) if index < live.len() => Ok(index),
            found => Err(Refusal {
                ambiguous: found == Match::Ambiguous,
                available: live.iter().map(|project| project.name.to_owned()).collect(),
            }),
        }
    }

    #[must_use]
    pub fn agent(&self, spoken: &str) -> Option<&AgentEntry> {
        let names = self.agents.iter().enumerate().flat_map(|(index, agent)| {
            agent
                .aliases
                .iter()
                .map(move |alias| (index, alias.as_str()))
        });
        match best_match(spoken, names) {
            Match::One(index) => self.agents.get(index),
            Match::Ambiguous | Match::None => None,
        }
    }

    #[must_use]
    pub fn effort(&self, spoken: &str) -> Option<&str> {
        let levels: Vec<&String> = self.efforts.keys().collect();
        let names = self
            .efforts
            .values()
            .enumerate()
            .flat_map(|(index, aliases)| aliases.iter().map(move |alias| (index, alias.as_str())));
        match best_match(spoken, names) {
            Match::One(index) => levels.get(index).map(|level| level.as_str()),
            Match::Ambiguous | Match::None => None,
        }
    }
}

fn check_aliases<'a>(
    entries: impl Iterator<Item = (String, &'a mut Vec<String>)>,
) -> Result<(), String> {
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for (owner, aliases) in entries {
        if aliases.is_empty() {
            return Err(format!("agent names: {owner:?} has no aliases"));
        }
        for alias in aliases {
            let normalized = normalize(alias);
            if normalized.is_empty() {
                return Err(format!("agent names: {owner:?} has an empty alias"));
            }
            if let Some(other) = seen.insert(normalized, owner.clone()) {
                return Err(format!(
                    "agent names: alias {alias:?} is used by {other:?} and {owner:?}"
                ));
            }
            *alias = alias.trim().to_owned();
        }
    }
    Ok(())
}

fn trimmed(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
targets:
  - id: proj_mono
    aliases: ["монорепа", "станция", "station lab"]
  - id: site
    aliases: ["сайт", "пейдж"]
  - id: proj_absent
    aliases: ["заметки"]
agents:
  - {aliases: ["опус", "opus"], provider: claude-code, model: opus-x}
  - {aliases: ["кодекс"], provider: codex}
efforts:
  low: ["низкий", "быстро"]
  high: ["высокий", "серьезно"]
"#;

    const LIVE: [Project<'static>; 3] = [
        Project {
            id: "proj_mono",
            name: "Mono",
        },
        Project {
            id: "proj_site",
            name: "Site",
        },
        Project {
            id: "proj_desk",
            name: "Desktop",
        },
    ];

    fn targets() -> AgentNames {
        AgentNames::parse(FILE.as_bytes()).expect("targets")
    }

    #[test]
    fn ids_names_and_aliases_resolve() {
        let targets = targets();
        for (spoken, index) in [
            ("proj_desk", 2),
            ("desktop", 2),
            ("в станции", 0),
            ("манарепе", 0),
            ("на сайте", 1),
            ("site", 1),
        ] {
            assert_eq!(targets.project(&LIVE, spoken), Ok(index), "{spoken}");
        }
    }

    #[test]
    fn a_refusal_lists_the_live_projects() {
        for spoken in ["заметки", "погода"] {
            let refusal = targets().project(&LIVE, spoken).expect_err("refused");
            assert!(!refusal.ambiguous);
            assert_eq!(refusal.available, ["Mono", "Site", "Desktop"]);
        }
    }

    #[test]
    fn two_projects_with_one_name_make_the_alias_ambiguous() {
        let live = [
            LIVE[1],
            Project {
                id: "proj_other",
                name: "site",
            },
        ];
        let refusal = targets().project(&live, "сайт").expect_err("refused");
        assert!(refusal.ambiguous);
    }

    #[test]
    fn agents_and_efforts_resolve_from_speech() {
        let targets = targets();
        let opus = targets.agent("опусом").expect("agent");
        assert_eq!(opus.model.as_deref(), Some("opus-x"));
        assert_eq!(targets.agent("кодексом").expect("agent").provider, "codex");
        assert_eq!(targets.agent("чайник"), None);
        assert_eq!(targets.effort("на низком"), Some("low"));
        assert_eq!(targets.effort("серьёзно"), Some("high"));
        assert_eq!(targets.effort("как-нибудь"), None);
    }

    #[test]
    fn a_worker_prompt_carries_the_rules_once() {
        let file = format!("{FILE}prompt_rules: |\n  Rules:\n  no deploys\n");
        let targets = AgentNames::parse(file.as_bytes()).expect("targets");
        let prompt = targets.worker_prompt("fix it").expect("prompt");
        assert_eq!(prompt, "fix it\n\nRules:\nno deploys");
        assert_eq!(targets.worker_prompt(&prompt), Ok(prompt.clone()));
        assert_eq!(
            self::targets().worker_prompt("fix it"),
            Ok("fix it".to_owned())
        );
    }

    #[test]
    fn the_size_limit_covers_the_rules() {
        let task = "x".repeat(MAX_PROMPT_BYTES);
        let mut targets = targets();
        assert_eq!(targets.worker_prompt(&task), Ok(task.clone()));
        targets.prompt_rules = "rules".to_owned();
        assert_eq!(targets.worker_prompt(&task), Err(PromptTooLong));
    }

    #[test]
    fn invalid_files_are_rejected() {
        for broken in [
            "targets: []",
            "targets: [{id: ' ', aliases: [a]}]",
            "targets: [{id: one, aliases: []}]",
            "targets: [{id: one, aliases: ['дом']}, {id: two, aliases: ['Дом']}]",
            "{targets: [{id: one, aliases: [a]}], agents: [{aliases: [b]}]}",
        ] {
            assert!(AgentNames::parse(broken.as_bytes()).is_err(), "{broken}");
        }
    }
}
