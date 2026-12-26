use std::collections::BTreeMap;
use std::path::PathBuf;

use buffa::Message as _;
use hub_protocol::channel::{self, AgentChoice, TargetList};
use hub_protocol::contract::{MAX_AGENT_FIELD_CHARS, MAX_FRAME_BYTES, MAX_LIST_ENTRIES};
use hub_protocol::key::ClientId;
use serde::{Deserialize, Serialize};

use crate::account::{ADMINISTRATOR, Account};
use crate::private_file::{read_owned_by, read_private_of};
use crate::t3::{Mode, ProjectId};

const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_ALIAS_CHARS: usize = 32;
const MAX_LIST_BYTES: usize = MAX_FRAME_BYTES / 4 * 3;
const MAX_RUNNING: u32 = 16;
const MAX_STARTS_A_DAY: u32 = 1000;
const MAX_HOURS: u32 = 7 * 24;

#[derive(Debug, thiserror::Error)]
pub enum AllowListError {
    #[error("the allow list cannot be read: {}", .0.kind())]
    Unreadable(#[from] std::io::Error),
    #[error("the allow list is not valid JSON of the expected shape")]
    Malformed,
    #[error("a client of the allow list is not a client id")]
    Client,
    #[error("a client has more targets than its list can carry")]
    Size,
    #[error("a limit is out of range")]
    Limits,
    #[error("a target has a bad alias, project, provider, model or effort")]
    Target,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Workspace {
    #[default]
    Worktree,
    Project,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    pub running: u32,
    pub starts_per_day: u32,
    pub hours_per_task: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            running: 2,
            starts_per_day: 20,
            hours_per_task: 2,
        }
    }
}

impl Limits {
    fn are_sane(self) -> bool {
        (1..=MAX_RUNNING).contains(&self.running)
            && (1..=MAX_STARTS_A_DAY).contains(&self.starts_per_day)
            && (1..=MAX_HOURS).contains(&self.hours_per_task)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effort {
    pub option: String,
    pub values: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub project: ProjectId,
    pub agents: Vec<Agent>,
    pub mode: Mode,
    #[serde(default)]
    pub workspace: Workspace,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientRules {
    #[serde(default)]
    pub limits: Limits,
    pub targets: BTreeMap<String, Target>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllowList {
    pub clients: BTreeMap<String, ClientRules>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChosenAgent {
    pub provider: String,
    pub model: String,
    pub effort: Option<(String, String)>,
}

pub trait Rules: Send + Sync + 'static {
    fn read(&self) -> Result<AllowList, AllowListError>;
}

#[derive(Clone, Debug)]
pub struct RulesFile {
    path: PathBuf,
    owner: Account,
}

impl RulesFile {
    #[must_use]
    pub const fn new(path: PathBuf, owner: Account) -> Self {
        Self { path, owner }
    }
}

impl Rules for RulesFile {
    fn read(&self) -> Result<AllowList, AllowListError> {
        let content = if self.owner == ADMINISTRATOR {
            read_owned_by(&self.path, self.owner, MAX_FILE_BYTES)?
        } else {
            read_private_of(&self.path, self.owner, MAX_FILE_BYTES)?
        };
        AllowList::parse(&content)
    }
}

impl AllowList {
    pub fn parse(content: &[u8]) -> Result<Self, AllowListError> {
        let list: Self = serde_json::from_slice(content).map_err(|_| AllowListError::Malformed)?;
        list.check()?;
        Ok(list)
    }

    pub fn check(&self) -> Result<(), AllowListError> {
        for (client, rules) in &self.clients {
            ClientId::parse(client).map_err(|_| AllowListError::Client)?;
            rules.check()?;
        }
        Ok(())
    }
}

impl ClientRules {
    #[must_use]
    pub fn listed(&self) -> TargetList {
        TargetList {
            aliases: self.targets.keys().cloned().collect(),
            targets: self
                .targets
                .iter()
                .map(|(alias, target)| target.listed(alias))
                .collect(),
            ..TargetList::default()
        }
    }

    fn check(&self) -> Result<(), AllowListError> {
        if !self.limits.are_sane() {
            return Err(AllowListError::Limits);
        }
        let valid = |(alias, target): (&String, &Target)| is_alias(alias) && target.is_valid();
        if !self.targets.iter().all(valid) {
            return Err(AllowListError::Target);
        }
        let size = usize::try_from(self.listed().encoded_len()).unwrap_or(usize::MAX);
        if self.targets.len() > MAX_LIST_ENTRIES || size > MAX_LIST_BYTES {
            return Err(AllowListError::Size);
        }
        Ok(())
    }
}

impl Target {
    #[must_use]
    pub fn choose(&self, wish: &AgentChoice) -> Option<ChosenAgent> {
        self.agents.iter().find_map(|agent| agent.choose(wish))
    }

    fn listed(&self, alias: &str) -> channel::Target {
        channel::Target {
            alias: alias.to_owned(),
            agents: self.agents.iter().map(Agent::listed).collect(),
            ..channel::Target::default()
        }
    }

    fn is_valid(&self) -> bool {
        !self.agents.is_empty() && self.agents.iter().all(Agent::is_valid)
    }
}

impl Agent {
    fn choose(&self, wish: &AgentChoice) -> Option<ChosenAgent> {
        let fits = |wanted: &str, own: &str| wanted.is_empty() || wanted == own;
        if !fits(&wish.provider, &self.provider) || !fits(&wish.model, &self.model) {
            return None;
        }
        let effort = match &self.effort {
            Some(effort) => Some(effort.choose(&wish.effort)?),
            None if wish.effort.is_empty() => None,
            None => return None,
        };
        Some(ChosenAgent {
            provider: self.provider.clone(),
            model: self.model.clone(),
            effort,
        })
    }

    fn listed(&self) -> channel::AgentOption {
        let effort = self.effort.as_ref();
        channel::AgentOption {
            provider: self.provider.clone(),
            model: self.model.clone(),
            efforts: effort.map_or_else(Vec::new, |effort| effort.values.clone()),
            ..channel::AgentOption::default()
        }
    }

    fn is_valid(&self) -> bool {
        is_field(&self.provider)
            && is_field(&self.model)
            && self.effort.as_ref().is_none_or(Effort::is_valid)
    }
}

impl Effort {
    fn choose(&self, wanted: &str) -> Option<(String, String)> {
        let fits = |value: &&String| wanted.is_empty() || wanted == value.as_str();
        let value = self.values.iter().find(fits)?;
        Some((self.option.clone(), value.clone()))
    }

    fn is_valid(&self) -> bool {
        is_field(&self.option)
            && !self.values.is_empty()
            && self.values.iter().all(|value| is_field(value))
    }
}

fn is_field(text: &str) -> bool {
    (1..=MAX_AGENT_FIELD_CHARS).contains(&text.len())
        && text.bytes().all(|byte| byte.is_ascii_graphic())
}

fn is_alias(alias: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    (1..=MAX_ALIAS_CHARS).contains(&alias.len()) && alias.bytes().all(allowed)
}

#[cfg(test)]
mod tests {
    use hub_testing::PrivateDirectory;
    use serde_json::{Value, json};

    use super::*;
    use crate::account::own_account;
    use crate::private_file::replace_private;

    const CLIENT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn entry() -> Value {
        json!({
            "project": "p-1", "mode": "auto-accept-edits",
            "agents": [
                {
                    "provider": "claudeAgent", "model": "m",
                    "effort": { "option": "effort", "values": ["low", "high"] },
                },
                { "provider": "codex", "model": "g" },
            ],
        })
    }

    fn of_client(client: &str, rules: &Value) -> Result<AllowList, AllowListError> {
        AllowList::parse(
            json!({ "clients": { client: rules } })
                .to_string()
                .as_bytes(),
        )
    }

    fn parse(targets: &Value) -> Result<AllowList, AllowListError> {
        of_client(CLIENT, &json!({ "targets": targets }))
    }

    fn wish(provider: &str, model: &str, effort: &str) -> AgentChoice {
        AgentChoice {
            provider: provider.to_owned(),
            model: model.to_owned(),
            effort: effort.to_owned(),
            ..AgentChoice::default()
        }
    }

    #[test]
    fn what_is_left_out_has_the_careful_value() {
        let list = parse(&json!({ "home": entry() })).expect("list");
        let rules = &list.clients[CLIENT];
        assert_eq!(rules.targets["home"].workspace, Workspace::Worktree);
        let Limits {
            running,
            starts_per_day,
            hours_per_task,
        } = rules.limits;
        assert_eq!((running, starts_per_day, hours_per_task), (2, 20, 2));
        let written = serde_json::to_vec(&list).expect("json");
        assert_eq!(AllowList::parse(&written).expect("again"), list);
    }

    #[test]
    fn a_choice_comes_only_from_the_list() {
        let list = parse(&json!({ "home": entry() })).expect("list");
        let target = &list.clients[CLIENT].targets["home"];
        let chosen = |wish: AgentChoice| {
            let agent = target.choose(&wish)?;
            Some((agent.provider, agent.effort.map(|(_, value)| value)))
        };
        let claude = |effort: &str| Some(("claudeAgent".to_owned(), Some(effort.to_owned())));
        assert_eq!(chosen(wish("", "", "")), claude("low"));
        assert_eq!(chosen(wish("", "", "high")), claude("high"));
        assert_eq!(
            chosen(wish("codex", "", "")),
            Some(("codex".to_owned(), None))
        );
        for (provider, model, effort) in [
            ("other", "", ""),
            ("codex", "m", ""),
            ("codex", "", "low"),
            ("", "", "max"),
        ] {
            assert_eq!(chosen(wish(provider, model, effort)), None);
        }
    }

    #[test]
    fn unknown_fields_full_access_and_bad_names_are_refused() {
        let agent = |provider: &str, values: Value| {
            json!([{ "provider": provider, "model": "m",
                "effort": { "option": "effort", "values": values } }])
        };
        for (field, value) in [
            ("mode", json!("full-access")),
            ("workspace", json!("root")),
            ("extra", json!(1)),
            ("project", json!("")),
            ("agents", json!([])),
            ("agents", agent("two words", json!(["low"]))),
            ("agents", agent("claudeAgent", json!([]))),
            (
                "agents",
                agent(&"a".repeat(MAX_AGENT_FIELD_CHARS + 1), json!(["low"])),
            ),
        ] {
            let mut bad = entry();
            bad[field] = value;
            assert!(parse(&json!({ "home": bad })).is_err(), "{field}");
        }
        for alias in ["", "Home", "a b", &"a".repeat(MAX_ALIAS_CHARS + 1)] {
            assert!(parse(&json!({ alias: entry() })).is_err(), "{alias:?}");
        }
        assert!(AllowList::parse(br#"{"targets":{}}"#).is_err());
        assert!(of_client("client", &json!({ "targets": {} })).is_err());
    }

    #[test]
    fn limits_have_bounds() {
        for limits in [
            json!({ "running": 0 }),
            json!({ "running": MAX_RUNNING + 1 }),
            json!({ "starts_per_day": MAX_STARTS_A_DAY + 1 }),
            json!({ "hours_per_task": MAX_HOURS + 1 }),
            json!({ "minutes": 1 }),
        ] {
            let rules = json!({ "limits": limits, "targets": {} });
            assert!(of_client(CLIENT, &rules).is_err(), "{limits}");
        }
        let rules = json!({ "limits": { "hours_per_task": 12 }, "targets": {} });
        let list = of_client(CLIENT, &rules).expect("list");
        assert_eq!(list.clients[CLIENT].limits.hours_per_task, 12);
    }

    #[test]
    fn a_list_that_does_not_fit_an_answer_is_refused() {
        let values: Vec<String> = (0..60).map(|number| format!("{number:0>60}")).collect();
        let mut wide = entry();
        wide["agents"][0]["effort"]["values"] = json!(values);
        let targets = |count: usize, entry: &Value| -> Value {
            let targets = (0..count).map(|number| (format!("t{number}"), entry.clone()));
            Value::Object(targets.collect())
        };
        assert!(parse(&targets(1, &wide)).is_ok());
        let refused = parse(&targets(5, &wide));
        assert!(matches!(refused, Err(AllowListError::Size)));
        let refused = parse(&targets(MAX_LIST_ENTRIES + 1, &entry()));
        assert!(matches!(refused, Err(AllowListError::Size)));
    }

    #[test]
    fn a_list_others_can_reach_is_refused() {
        let folder = PrivateDirectory::new();
        let path = folder.path().join("targets.json");
        let list = parse(&json!({ "home": entry() })).expect("list");
        let content = serde_json::to_vec(&list).expect("json");
        replace_private(&path, &content).expect("write");
        let user = own_account().expect("account");
        let file = RulesFile::new(path.clone(), user);
        assert_eq!(file.read().expect("list"), list);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;

            let open = std::fs::Permissions::from_mode(0o644);
            std::fs::set_permissions(&path, open).expect("mode");
            assert!(file.read().is_err());
            let closed = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(&path, closed).expect("mode");
            assert!(file.read().is_ok());
        }
        assert!(RulesFile::new(path, ADMINISTRATOR).read().is_err());
    }
}
