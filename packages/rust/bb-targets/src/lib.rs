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
    pub project: String,
    #[serde(default)]
    pub hub_target: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub title_prefix: Option<String>,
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
pub struct BbTargets {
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
        if self.hub_target.as_deref() == Some(project.id) {
            return true;
        }
        if let Some(suffix) = self.project.strip_prefix('*') {
            return project
                .name
                .trim()
                .to_lowercase()
                .ends_with(&suffix.to_lowercase());
        }
        project.id.trim() == self.project || normalize(project.name) == normalize(&self.project)
    }
}

impl BbTargets {
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        let mut file: Self =
            serde_saphyr::from_slice(data).map_err(|error| format!("bb targets: {error}"))?;
        if file.targets.is_empty() {
            return Err("bb targets: at least one target is required".to_owned());
        }
        file.prompt_rules = file.prompt_rules.trim().to_owned();
        for entry in &mut file.targets {
            entry.project = entry.project.trim().to_owned();
            entry.hub_target = trimmed(entry.hub_target.take());
            entry.provider = trimmed(entry.provider.take());
            entry.model = trimmed(entry.model.take());
            entry.effort = trimmed(entry.effort.take());
            entry.title_prefix = trimmed(entry.title_prefix.take());
            if entry.project.trim_start_matches('*').is_empty() {
                return Err("bb targets: project is required".to_owned());
            }
        }
        for agent in &mut file.agents {
            agent.provider = agent.provider.trim().to_owned();
            agent.model = trimmed(agent.model.take());
            if agent.provider.is_empty() {
                return Err("bb targets: an agent needs a provider".to_owned());
            }
        }
        check_aliases(
            file.targets
                .iter_mut()
                .map(|entry| (entry.project.clone(), &mut entry.aliases)),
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

    pub fn project(
        &self,
        live: &[Project<'_>],
        spoken: &str,
    ) -> Result<(usize, Option<&TargetEntry>), Refusal> {
        let entry_of =
            |project: Project<'_>| self.targets.iter().find(|entry| entry.names(project));
        if let Some(index) = live.iter().position(|project| project.id == spoken.trim()) {
            return Ok((index, entry_of(live[index])));
        }
        let named = live
            .iter()
            .enumerate()
            .map(|(index, project)| (index, project.name));
        let aliased = live.iter().enumerate().flat_map(|(index, project)| {
            entry_of(*project).into_iter().flat_map(move |entry| {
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
            Match::One(index) if index < live.len() => Ok((index, entry_of(live[index]))),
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
    pub fn provider_model(&self, provider: &str) -> Option<&str> {
        self.agents
            .iter()
            .filter(|agent| agent.provider == provider)
            .find_map(|agent| agent.model.as_deref())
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
            return Err(format!("bb targets: {owner:?} has no aliases"));
        }
        for alias in aliases {
            let normalized = normalize(alias);
            if normalized.is_empty() {
                return Err(format!("bb targets: {owner:?} has an empty alias"));
            }
            if let Some(other) = seen.insert(normalized, owner.clone()) {
                return Err(format!(
                    "bb targets: alias {alias:?} is used by {other:?} and {owner:?}"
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
  - project: proj_mono
    aliases: ["монорепа", "станция", "station lab"]
  - project: "*.github.io"
    aliases: ["сайт", "пейдж"]
  - project: proj_absent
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
            name: "someone.github.io",
        },
        Project {
            id: "proj_desk",
            name: "Desktop",
        },
    ];

    fn targets() -> BbTargets {
        BbTargets::parse(FILE.as_bytes()).expect("targets")
    }

    #[test]
    fn ids_names_aliases_and_suffixes_resolve() {
        let targets = targets();
        for (spoken, index) in [
            ("proj_desk", 2),
            ("desktop", 2),
            ("в станции", 0),
            ("манарепе", 0),
            ("на сайте", 1),
            ("someone.github.io", 1),
        ] {
            let found = targets.project(&LIVE, spoken).map(|(index, _)| index);
            assert_eq!(found, Ok(index), "{spoken}");
        }
    }

    #[test]
    fn a_target_of_the_hub_answers_to_the_spoken_names_of_its_project() {
        let file = FILE.replace(
            "project: proj_mono",
            "project: proj_mono\n    hub_target: monorepo",
        );
        let targets = BbTargets::parse(file.as_bytes()).expect("targets");
        let live = ["monorepo", "notes"].map(|alias| Project {
            id: alias,
            name: alias,
        });
        for spoken in ["в станции", "монорепа", "monorepo"] {
            let found = targets.project(&live, spoken).map(|(index, _)| index);
            assert_eq!(found, Ok(0), "{spoken}");
        }
        assert!(targets.project(&live, "сайт").is_err());
    }

    #[test]
    fn a_refusal_lists_the_live_projects() {
        for spoken in ["заметки", "погода"] {
            let refusal = targets().project(&LIVE, spoken).expect_err("refused");
            assert!(!refusal.ambiguous);
            assert_eq!(refusal.available, ["Mono", "someone.github.io", "Desktop"]);
        }
    }

    #[test]
    fn two_sites_make_the_alias_ambiguous() {
        let live = [
            LIVE[1],
            Project {
                id: "proj_other",
                name: "other.github.io",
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
        assert_eq!(targets.provider_model("claude-code"), Some("opus-x"));
        assert_eq!(targets.provider_model("codex"), None);
        assert_eq!(targets.effort("на низком"), Some("low"));
        assert_eq!(targets.effort("серьёзно"), Some("high"));
        assert_eq!(targets.effort("как-нибудь"), None);
    }

    #[test]
    fn a_worker_prompt_carries_the_rules_once() {
        let file = format!("{FILE}prompt_rules: |\n  Rules:\n  no deploys\n");
        let targets = BbTargets::parse(file.as_bytes()).expect("targets");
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
            "targets: [{project: '*', aliases: [a]}]",
            "targets: [{project: one, aliases: []}]",
            "targets: [{project: one, aliases: ['дом']}, {project: two, aliases: ['Дом']}]",
            "{targets: [{project: one, aliases: [a]}], agents: [{aliases: [b]}]}",
        ] {
            assert!(BbTargets::parse(broken.as_bytes()).is_err(), "{broken}");
        }
    }
}
