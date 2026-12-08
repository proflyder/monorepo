use std::collections::BTreeSet;

use serde::Deserialize;

use super::schedule::{Schedule, Span};
use crate::config::{AccountConnectors, Channel, InstanceConfig, ProcessMode, RunnerConfig};
use crate::isolation::BUILTIN_TOOLS_PLACEHOLDER;
use crate::writes;

pub const CHANNEL_PREFIX: &str = "watch-";
pub const SESSION_PREFIX: &str = "watch-";
const MAX_ID_CHARS: usize = 24;
const MAX_ACTION_ID_CHARS: usize = 16;
const MAX_LABEL_CHARS: usize = 40;
const DEFAULT_STALE_SECONDS: u64 = 7 * 86_400;
const DEFAULT_MAX_SLEEP_SECONDS: u64 = 86_400;
const POLL_PHASE: &str = "poll";
const FOLLOWUP_PHASE: &str = "followup";
const ACTION_PHASE: &str = "action";
const POLICY_PLACEHOLDERS: [&str; 3] = [
    BUILTIN_TOOLS_PLACEHOLDER,
    "{allowed_tools}",
    "{denied_tools}",
];

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchConfig {
    pub id: String,
    pub schedule: Schedule,
    pub session_title: String,
    pub prompt: String,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub followup: Option<Followup>,
    #[serde(default)]
    pub actions: Vec<WatchAction>,
    #[serde(default = "default_stale_after")]
    pub stale_after: Span,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub connectors: Vec<String>,
    #[serde(default)]
    pub timeout: Option<Span>,
    #[serde(default = "default_max_sleep")]
    pub max_sleep: Span,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub telegram_chat: Option<ChatRef>,
    #[serde(default)]
    pub telegram_threads: bool,
    #[serde(skip)]
    pub split_phases: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum ChatRef {
    Id(i64),
    Name(String),
}

impl ChatRef {
    #[must_use]
    pub fn id(&self) -> Option<i64> {
        match self {
            Self::Id(id) => Some(*id),
            Self::Name(name) => name.trim().parse().ok(),
        }
    }

    #[must_use]
    pub fn chat_id(&self) -> serde_json::Value {
        match (self.id(), self) {
            (Some(id), _) => serde_json::Value::from(id),
            (None, Self::Name(name)) => serde_json::Value::from(name.trim()),
            (None, Self::Id(id)) => serde_json::Value::from(*id),
        }
    }

    #[must_use]
    pub fn label(&self) -> String {
        match (self.id(), self) {
            (Some(id), _) => id.to_string(),
            (None, Self::Name(name)) => name.trim().to_owned(),
            (None, Self::Id(id)) => id.to_string(),
        }
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        if self.id().is_some_and(|id| id != 0) {
            return true;
        }
        match self {
            Self::Name(name) => name.trim().strip_prefix('@').is_some_and(|handle| {
                (4..=32).contains(&handle.len())
                    && handle
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
            }),
            Self::Id(_) => false,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Followup {
    pub after: Span,
    pub prompt: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchAction {
    pub id: String,
    pub label: String,
    pub prompt: String,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning: Option<String>,
}

#[derive(Clone, Copy)]
struct Tuning<'a> {
    model: Option<&'a String>,
    reasoning: Option<&'a String>,
}

impl<'a> Tuning<'a> {
    const fn of(model: &'a Option<String>, reasoning: &'a Option<String>) -> Self {
        Self {
            model: model.as_ref(),
            reasoning: reasoning.as_ref(),
        }
    }

    const fn is_set(self) -> bool {
        self.model.is_some() || self.reasoning.is_some()
    }
}

const fn default_stale_after() -> Span {
    Span(DEFAULT_STALE_SECONDS)
}

const fn default_max_sleep() -> Span {
    Span(DEFAULT_MAX_SLEEP_SECONDS)
}

impl WatchConfig {
    #[must_use]
    pub fn channel_name(&self) -> String {
        format!("{CHANNEL_PREFIX}{}", self.id)
    }

    fn phase_channel(&self, phase: &str) -> String {
        format!("{}.{phase}", self.channel_name())
    }

    fn all_phases(&self) -> Vec<(String, Tuning<'_>, Vec<String>)> {
        let mut phases = vec![(
            self.phase_channel(POLL_PHASE),
            Tuning::of(&self.model, &self.reasoning),
            vec![writes::watch_phase_scope(&self.id, writes::POLL)],
        )];
        if let Some(followup) = &self.followup {
            phases.push((
                self.phase_channel(FOLLOWUP_PHASE),
                Tuning::of(&followup.model, &followup.reasoning),
                vec![writes::watch_phase_scope(&self.id, writes::FOLLOWUP)],
            ));
        }
        for action in &self.actions {
            phases.push((
                self.phase_channel(&format!("{ACTION_PHASE}.{}", action.id)),
                Tuning::of(&action.model, &action.reasoning),
                writes::action_scopes(&self.id, &action.id),
            ));
        }
        phases.push((
            self.reply_channel(),
            Tuning {
                model: None,
                reasoning: None,
            },
            writes::action_scopes(&self.id, writes::REPLY_ACTION),
        ));
        phases
    }

    fn tuned(&self, channel: String) -> String {
        if self.split_phases.contains(&channel) {
            channel
        } else {
            self.channel_name()
        }
    }

    #[must_use]
    pub fn reply_channel(&self) -> String {
        self.phase_channel(&format!("{ACTION_PHASE}.{}", writes::REPLY_ACTION))
    }

    #[must_use]
    pub fn poll_channel(&self) -> String {
        self.tuned(self.phase_channel(POLL_PHASE))
    }

    #[must_use]
    pub fn followup_channel(&self) -> String {
        self.tuned(self.phase_channel(FOLLOWUP_PHASE))
    }

    #[must_use]
    pub fn action_channel(&self, action: &str) -> String {
        self.tuned(self.phase_channel(&format!("{ACTION_PHASE}.{action}")))
    }

    #[must_use]
    pub fn own_session(&self) -> String {
        format!("{SESSION_PREFIX}{}", self.id)
    }

    #[must_use]
    pub fn session(&self) -> String {
        self.session
            .as_deref()
            .map(str::trim)
            .filter(|target| !target.is_empty())
            .map_or_else(|| self.own_session(), str::to_owned)
    }

    #[must_use]
    pub fn has_own_session(&self) -> bool {
        self.session() == self.own_session()
    }

    #[must_use]
    pub fn action(&self, id: &str) -> Option<&WatchAction> {
        self.actions.iter().find(|action| action.id == id)
    }

    #[must_use]
    pub fn zone(&self) -> jiff::tz::TimeZone {
        self.timezone
            .clone()
            .or_else(|| std::env::var("TZ").ok())
            .and_then(|name| jiff::tz::TimeZone::get(name.trim_start_matches(':')).ok())
            .unwrap_or(jiff::tz::TimeZone::UTC)
    }
}

pub fn base_channel(config: &InstanceConfig, explicit: Option<&String>) -> Option<String> {
    explicit
        .cloned()
        .or_else(|| {
            config
                .telegram
                .as_ref()
                .map(|telegram| telegram.channel.clone())
        })
        .or_else(|| config.api.as_ref().map(|api| api.sessions_channel.clone()))
        .or_else(|| {
            config
                .channels
                .iter()
                .find(|(_, channel)| !channel.synthesized)
                .map(|(name, _)| name.clone())
        })
}

pub fn derive_channel(
    config: &InstanceConfig,
    base: &str,
    tools: &[String],
    connectors: &[String],
) -> Result<Channel, String> {
    let template = config
        .channels
        .get(base)
        .ok_or_else(|| format!("unknown channel {base}"))?;
    let mut channel: Channel = template.clone();
    channel.process = ProcessMode::Cold;
    channel.reply_budget_ms = None;
    channel.write_scopes.clear();
    channel.allow_tools.extend(tools.iter().cloned());
    channel.allow_tools.extend(connectors.iter().cloned());
    channel.account_connectors = !connectors.is_empty();
    channel.required_connectors = connectors.to_vec();
    if channel.account_connectors
        && let Some(connectors) = &config.account_connectors
    {
        channel
            .allow_tools
            .extend(connectors.allow_tools.iter().cloned());
        channel
            .deny_tools
            .extend(connectors.deny_builtin_tools.iter().cloned());
    }
    channel.synthesized = true;
    Ok(channel)
}

pub fn install_channels(config: &mut InstanceConfig) -> Result<(), String> {
    config.channels.retain(|_, channel| !channel.synthesized);
    let writes = config.write_tools.clone();
    for watch in &mut config.watches {
        watch.split_phases = watch
            .all_phases()
            .into_iter()
            .filter(|(name, tuning, scopes)| {
                tuning.is_set() || writes.has_grants(scopes) || *name == watch.reply_channel()
            })
            .map(|(name, _, _)| name)
            .collect();
    }
    for watch in &config.watches {
        let name = watch.channel_name();
        if config
            .channels
            .get(&name)
            .is_some_and(|channel| channel.synthesized)
        {
            return Err(format!("watches: id {} is declared twice", watch.id));
        }
        if config.channels.contains_key(&name) {
            return Err(format!(
                "channels.{name} is reserved for watch {}",
                watch.id
            ));
        }
        let base = base_channel(config, watch.channel.as_ref())
            .ok_or_else(|| format!("watches.{}: no channel to run in", watch.id))?;
        let channel = derive_channel(config, &base, &watch.tools, &watch.connectors)
            .map_err(|error| format!("watches.{}: {error}", watch.id))?;
        for (phase, tuning, scopes) in watch.all_phases() {
            if !watch.split_phases.contains(&phase) {
                continue;
            }
            let mut tuned = channel.clone();
            tuned.write_scopes = scopes;
            if let Some(model) = tuning.model {
                tuned.model = Some(model.clone());
            }
            if let Some(reasoning) = tuning.reasoning {
                tuned.reasoning = Some(reasoning.clone());
            }
            config.channels.insert(phase, tuned);
        }
        config.channels.insert(name, channel);
    }
    Ok(())
}

fn is_id(text: &str, limit: usize, extra: char) -> bool {
    (1..=limit).contains(&text.len())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == extra)
}

pub fn validate(config: &InstanceConfig) -> Result<(), String> {
    if config
        .mcp_servers
        .get(super::mcp::SERVER)
        .is_some_and(|server| !server.builtin)
    {
        return Err(format!(
            "mcp_servers.{} is reserved for the built-in watch tools",
            super::mcp::SERVER
        ));
    }
    let mut ids = BTreeSet::new();
    for watch in &config.watches {
        let id = &watch.id;
        if !is_id(id, MAX_ID_CHARS, '-') {
            return Err(format!(
                "watches: id {id:?} must be [a-z0-9-], 1-{MAX_ID_CHARS} chars"
            ));
        }
        if !ids.insert(id.as_str()) {
            return Err(format!("watches: id {id} is declared twice"));
        }
        let blank = |text: &str| text.trim().is_empty();
        if blank(&watch.session_title) || blank(&watch.prompt) {
            return Err(format!(
                "watches.{id}: session_title and prompt are required"
            ));
        }
        if watch
            .followup
            .as_ref()
            .is_some_and(|followup| blank(&followup.prompt))
        {
            return Err(format!("watches.{id}: followup.prompt is required"));
        }
        let tunings = [Tuning::of(&watch.model, &watch.reasoning)]
            .into_iter()
            .chain(
                watch
                    .followup
                    .iter()
                    .map(|f| Tuning::of(&f.model, &f.reasoning)),
            )
            .chain(
                watch
                    .actions
                    .iter()
                    .map(|a| Tuning::of(&a.model, &a.reasoning)),
            );
        for tuning in tunings {
            if tuning
                .model
                .into_iter()
                .chain(tuning.reasoning)
                .any(|value| blank(value))
            {
                return Err(format!(
                    "watches.{id}: model and reasoning must not be empty"
                ));
            }
        }
        if let Some(zone) = &watch.timezone
            && jiff::tz::TimeZone::get(zone).is_err()
        {
            return Err(format!("watches.{id}: unknown timezone {zone}"));
        }
        if !watch.has_own_session() && !shared_target_exists(config, watch) {
            return Err(format!(
                "watches.{id}: session {} must be a pinned session of this instance: {}, {} with chat.alerts, or watch-<id> of a watch without session",
                watch.session(),
                crate::tracks::SESSION,
                crate::conversations::ALERTS_SESSION,
            ));
        }
        if let Some(channel) = &watch.channel
            && !config
                .channels
                .get(channel)
                .is_some_and(|channel| !channel.synthesized)
        {
            return Err(format!("watches.{id}: unknown channel {channel}"));
        }
        let mut actions = BTreeSet::new();
        for action in &watch.actions {
            if !is_id(&action.id, MAX_ACTION_ID_CHARS, '_')
                || action.id == writes::REPLY_ACTION
                || !actions.insert(action.id.as_str())
            {
                return Err(format!(
                    "watches.{id}: action id {:?} must be unique [a-z0-9_], 1-{MAX_ACTION_ID_CHARS} chars",
                    action.id
                ));
            }
            if blank(&action.label)
                || action.label.chars().count() > MAX_LABEL_CHARS
                || blank(&action.prompt)
            {
                return Err(format!(
                    "watches.{id}.actions.{}: label (up to {MAX_LABEL_CHARS} chars) and prompt are required",
                    action.id
                ));
            }
        }
        if watch
            .tools
            .iter()
            .chain(&watch.connectors)
            .any(|pattern| blank(pattern))
        {
            return Err(format!("watches.{id}: tool patterns must not be empty"));
        }
        if !watch.connectors.is_empty() {
            check_connectors(config, &format!("watches.{id}"))?;
        }
        if let Some(target) = &watch.telegram_chat {
            if !target.is_valid() {
                return Err(format!(
                    "watches.{id}: telegram_chat must be a numeric chat id or @username"
                ));
            }
            if config.telegram.is_none() {
                return Err(format!(
                    "watches.{id}: telegram_chat needs the telegram block of the instance"
                ));
            }
        }
        if watch.telegram_threads && watch.telegram_chat.is_none() {
            return Err(format!(
                "watches.{id}: telegram_threads needs telegram_chat"
            ));
        }
    }
    Ok(())
}

fn shared_target_exists(config: &InstanceConfig, watch: &WatchConfig) -> bool {
    let target = watch.session();
    (target == crate::tracks::SESSION && config.tracks.is_some())
        || (target == crate::conversations::ALERTS_SESSION && config.chat.alerts.is_some())
        || config.watches.iter().any(|other| {
            other.id != watch.id && other.has_own_session() && other.own_session() == target
        })
}

pub fn check_connectors(config: &InstanceConfig, owner: &str) -> Result<(), String> {
    let base = match &config.runner {
        RunnerConfig::Fake => return Ok(()),
        RunnerConfig::CliRpc(_) => {
            return Err(format!(
                "{owner}: connectors need a runner that reads account connectors (cli-stream)"
            ));
        }
        RunnerConfig::CliStream(runner) => &runner.args.base,
    };
    let Some(connectors) = &config.account_connectors else {
        return Err(format!(
            "{owner}: connectors need the account_connectors block of the instance"
        ));
    };
    if connectors.replace_arg_groups.is_empty() {
        return Err("account_connectors.replace_arg_groups must not be empty".into());
    }
    for replacement in &connectors.replace_arg_groups {
        if !base.contains(&replacement.from) {
            return Err(format!(
                "account_connectors: group {:?} is not one of the base argument groups",
                replacement.from
            ));
        }
        let touches_policy = replacement.from.iter().chain(&replacement.to).any(|arg| {
            POLICY_PLACEHOLDERS
                .iter()
                .any(|placeholder| arg.contains(placeholder))
        });
        if touches_policy {
            return Err(
                "account_connectors must not replace the tool policy argument groups".into(),
            );
        }
    }
    check_dropped_groups(config, connectors, base)
}

fn check_dropped_groups(
    config: &InstanceConfig,
    connectors: &AccountConnectors,
    base: &[Vec<String>],
) -> Result<(), String> {
    if connectors
        .allow_tools
        .iter()
        .chain(&connectors.deny_builtin_tools)
        .any(|tool| tool.trim().is_empty())
    {
        return Err("account_connectors: tool names must not be empty".into());
    }
    if let Some(tool) = connectors.allow_tools.iter().find(|tool| {
        connectors
            .deny_builtin_tools
            .iter()
            .any(|pattern| crate::policy::matches(pattern, tool))
    }) {
        return Err(format!(
            "account_connectors: allow_tools {tool} is in deny_builtin_tools"
        ));
    }
    if connectors.drop_arg_groups.is_empty() {
        return Ok(());
    }
    for group in &connectors.drop_arg_groups {
        if !base.contains(group) {
            return Err(format!(
                "account_connectors: dropped group {group:?} is not one of the base argument groups"
            ));
        }
        let has = |placeholder: &str| group.iter().any(|arg| arg.contains(placeholder));
        if !has(BUILTIN_TOOLS_PLACEHOLDER)
            || POLICY_PLACEHOLDERS[1..]
                .iter()
                .any(|placeholder| has(placeholder))
        {
            return Err(format!(
                "account_connectors may only drop the groups that pin {BUILTIN_TOOLS_PLACEHOLDER}"
            ));
        }
    }
    if connectors.deny_builtin_tools.is_empty() {
        return Err(
            "account_connectors: dropping the built-in tool set needs deny_builtin_tools".into(),
        );
    }
    let kept = crate::cli_stream::connector_base(config, base);
    for placeholder in &POLICY_PLACEHOLDERS[1..] {
        if !kept.iter().flatten().any(|arg| arg.contains(placeholder)) {
            return Err(format!(
                "account_connectors: connector channels must keep {placeholder}"
            ));
        }
    }
    let guarantees = match &config.runner {
        RunnerConfig::CliStream(runner) => &runner.guarantees.arg_groups,
        _ => return Ok(()),
    };
    let replaced = |group: &Vec<String>| {
        connectors
            .replace_arg_groups
            .iter()
            .any(|replacement| &replacement.from == group)
            || connectors.drop_arg_groups.contains(group)
    };
    if !guarantees
        .iter()
        .any(|group| !replaced(group) && kept.contains(group))
    {
        return Err(
            "account_connectors: connector channels must keep a guaranteed deny-unlisted group"
                .into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::config::InstanceConfig;

    const BASE: &str = "
instance: work
state_dir: /srv/agent
persona_file: persona.md
channels:
  chat:
    builtin_tools: []
runner:
  kind: cli-stream
  args:
    base:
      - [\"--deny-unlisted\"]
      - [\"--builtin\", \"{builtin_tools}\"]
      - [\"--only-these-servers\", \"--servers\", \"{mcp_config}\"]
      - [\"--allow\", \"{allowed_tools}\"]
  guarantees:
    config_dir_env: CLI_CONFIG
    arg_groups:
      - [\"--deny-unlisted\"]
      - [\"--builtin\", \"{builtin_tools}\"]
      - [\"--only-these-servers\", \"--servers\", \"{mcp_config}\"]
  process:
    program: /bin/cli
    env:
      HOME: /srv/agent/home
      CLI_CONFIG: /srv/agent/cli
";

    const CONNECTORS: &str = "account_connectors:
  replace_arg_groups:
    - from: [\"--only-these-servers\", \"--servers\", \"{mcp_config}\"]
      to: [\"--servers\", \"{mcp_config}\"]
";

    fn watch(extra: &str) -> String {
        format!(
            "watches:
  - id: inbox
    schedule: \"0 9 * * 1-5\"
    session_title: Inbox
    prompt: Look.
    actions:
      - {{ id: draft, label: Draft, prompt: Draft it., confirm: true }}
{extra}"
        )
    }

    fn check(text: &str) -> Result<InstanceConfig, String> {
        InstanceConfig::parse(text, Path::new("/")).map_err(|error| error.to_string())
    }

    #[test]
    fn a_watch_gets_its_own_cold_channel_from_the_base_channel() {
        let config = check(&format!(
            "{BASE}{}",
            watch("    tools: [\"mcp__notes__*\"]\n")
        ))
        .unwrap();
        let channel = &config.channels["watch-inbox"];
        assert!(channel.synthesized);
        assert!(!channel.account_connectors);
        assert_eq!(channel.allow_tools, vec!["mcp__notes__*".to_owned()]);
        assert_eq!(config.watches[0].session(), "watch-inbox");
    }

    #[test]
    fn connectors_need_the_instance_replacement_block() {
        let text = format!(
            "{BASE}{}",
            watch("    connectors: [\"mcp__account_mail__*\"]\n")
        );
        assert!(check(&text).unwrap_err().contains("account_connectors"));
        let config = check(&format!("{text}{CONNECTORS}")).unwrap();
        assert!(config.channels["watch-inbox"].account_connectors);
        let base = match &config.runner {
            crate::config::RunnerConfig::CliStream(runner) => runner.args.base.clone(),
            _ => unreachable!(),
        };
        let replaced = crate::cli_stream::connector_base(&config, &base);
        assert_eq!(
            replaced[2],
            vec!["--servers".to_owned(), "{mcp_config}".to_owned()]
        );
        assert_eq!(replaced[3], base[3]);
        let policy = CONNECTORS.replace(
            "[\"--only-these-servers\", \"--servers\", \"{mcp_config}\"]",
            "[\"--allow\", \"{allowed_tools}\"]",
        );
        assert!(
            check(&format!("{text}{policy}"))
                .unwrap_err()
                .contains("tool policy")
        );
        let forbidden = CONNECTORS.replace("to: [", "to: [\"--bypass\", ");
        assert!(
            check(&format!("{text}{forbidden}"))
                .unwrap_err()
                .contains("forbidden")
        );
    }

    const DROP: &str = "  drop_arg_groups:
    - [\"--builtin\", \"{builtin_tools}\"]
  deny_builtin_tools: [run_shell, write_file]
  allow_tools: [find_tools]
";

    fn rendered(config: &InstanceConfig, channel: &str) -> Vec<String> {
        let crate::config::RunnerConfig::CliStream(runner) = &config.runner else {
            unreachable!()
        };
        let policies = crate::policy::resolve(config, &runner.process.default_deny_tools).unwrap();
        let policy = &policies[channel];
        let base = if config.channels[channel].account_connectors {
            crate::cli_stream::connector_base(config, &runner.args.base)
        } else {
            runner.args.base.clone()
        };
        let mut vars = std::collections::BTreeMap::new();
        vars.insert("builtin_tools", String::new());
        vars.insert("mcp_config", "mcp.json".to_owned());
        vars.insert("allowed_tools", policy.allow.join(","));
        vars.insert("denied_tools", policy.deny.join(","));
        crate::process::expand(&base, &vars)
    }

    #[test]
    fn connector_channels_drop_the_builtin_pin_and_deny_builtins() {
        let text = format!(
            "{}{}{CONNECTORS}{DROP}",
            BASE.replace(
                "      - [\"--allow\", \"{allowed_tools}\"]\n",
                "      - [\"--allow\", \"{allowed_tools}\"]\n      - [\"--deny\", \"{denied_tools}\"]\n",
            ),
            watch("    tools: [\"mcp__notes__*\"]\n    connectors: [\"mcp__account_mail__*\"]\n")
        );
        let config = check(&text).unwrap();
        assert_eq!(
            rendered(&config, "watch-inbox"),
            [
                "--deny-unlisted",
                "--servers",
                "mcp.json",
                "--allow",
                "mcp__notes__*,mcp__account_mail__*,find_tools",
                "--deny",
                "run_shell,write_file",
            ]
        );
        assert_eq!(
            rendered(&config, "chat"),
            [
                "--deny-unlisted",
                "--builtin",
                "",
                "--only-these-servers",
                "--servers",
                "mcp.json",
            ]
        );
    }

    #[test]
    fn dropping_groups_cannot_widen_the_tool_policy() {
        let text = format!(
            "{BASE}{}{CONNECTORS}",
            watch("    connectors: [\"mcp__account_mail__*\"]\n")
        );
        let cases = [
            (
                DROP.replace("[run_shell, write_file]", "[]"),
                "deny_builtin_tools",
            ),
            (
                DROP.replace(
                    "[\"--builtin\", \"{builtin_tools}\"]",
                    "[\"--deny-unlisted\"]",
                ),
                "only drop",
            ),
            (
                DROP.replace(
                    "[\"--builtin\", \"{builtin_tools}\"]",
                    "[\"--allow\", \"{allowed_tools}\"]",
                ),
                "only drop",
            ),
            (
                DROP.replace("find_tools", "run_shell"),
                "deny_builtin_tools",
            ),
            (DROP.to_owned(), "{denied_tools}"),
        ];
        for (drop, expected) in cases {
            let error = check(&format!("{text}{drop}")).unwrap_err();
            assert!(error.contains(expected), "{drop}: {error}");
        }
        let no_guarantee = text
            .replace(
                "      - [\"--allow\", \"{allowed_tools}\"]\n",
                "      - [\"--allow\", \"{allowed_tools}\"]\n      - [\"--deny\", \"{denied_tools}\"]\n",
            )
            .replace("    arg_groups:\n      - [\"--deny-unlisted\"]\n", "    arg_groups:\n");
        let error = check(&format!("{no_guarantee}{DROP}")).unwrap_err();
        assert!(error.contains("guaranteed"), "{error}");
    }

    #[test]
    fn invalid_watches_are_rejected() {
        let cases = [
            ("    timezone: Mars/Base\n", "timezone"),
            ("    channel: missing\n", "unknown channel"),
            ("    stale_after: 0\n", "positive"),
        ];
        for (extra, expected) in cases {
            let error = check(&format!("{BASE}{}", watch(extra))).unwrap_err();
            assert!(error.contains(expected), "{extra}: {error}");
        }
        let twice = format!("{BASE}{}{}", watch(""), watch("").replace("watches:\n", ""));
        assert!(check(&twice).unwrap_err().contains("twice"));
        let bad_action = watch("").replace("id: draft", "id: Draft");
        assert!(
            check(&format!("{BASE}{bad_action}"))
                .unwrap_err()
                .contains("action id")
        );
        let bad_schedule = watch("").replace("\"0 9 * * 1-5\"", "\"0 25 * * *\"");
        assert!(check(&format!("{BASE}{bad_schedule}")).is_err());
        let reserved = BASE.replace("  chat:\n", "  watch-inbox: {}\n  chat:\n");
        assert!(
            check(&format!("{reserved}{}", watch("")))
                .unwrap_err()
                .contains("reserved")
        );
    }

    #[test]
    fn a_watch_may_deliver_only_into_a_pinned_session_of_the_instance() {
        let second = |session: &str| {
            format!(
                "  - id: second\n    schedule: 1h\n    session_title: Second\n    prompt: Look.\n    session: {session}\n"
            )
        };
        let tracks = "tracks:\n  listen: 127.0.0.1:8651\n";
        let alerts = "chat:\n  alerts: { title: Alerts }\n";
        let ok = [
            format!("{BASE}{}{}{tracks}", watch(""), second("tracks")),
            format!("{BASE}{}{}", watch(""), second("watch-inbox")),
            format!("{BASE}{}{}{alerts}", watch(""), second("home-app")),
        ];
        for text in ok {
            let config = check(&text).unwrap();
            let second = &config.watches[1];
            assert!(!second.has_own_session());
            assert_eq!(second.own_session(), "watch-second");
            assert!(config.channels.contains_key("watch-second"));
        }
        let bad = [
            format!("{BASE}{}{}", watch(""), second("tracks")),
            format!("{BASE}{}{}", watch(""), second("home-app")),
            format!("{BASE}{}{}", watch(""), second("speaker")),
            format!("{BASE}{}{}", watch(""), second("watch-missing")),
            format!("{BASE}{}{}", watch(""), second("main")),
            format!(
                "{BASE}{}{}{}",
                watch("    session: watch-second\n"),
                second("watch-third"),
                "  - id: third\n    schedule: 1h\n    session_title: Third\n    prompt: Look.\n"
            ),
        ];
        for text in bad {
            let error = check(&text).unwrap_err();
            assert!(error.contains("pinned session"), "{error}");
        }
        for own in ["\"\"", "watch-second"] {
            let config = check(&format!("{BASE}{}{}", watch(""), second(own))).unwrap();
            assert!(config.watches[1].has_own_session(), "{own}");
        }
    }

    #[test]
    fn cli_config_files_merge_into_the_cli_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let text = BASE.replace("/srv/agent", &root)
            + "cli_config_files:\n  - path: settings.json\n    merge:\n      projects:\n        \"{working_dir}\": { trusted: true }\n";
        let config = check(&text).unwrap();
        std::fs::create_dir_all(dir.path().join("cli")).unwrap();
        std::fs::write(
            dir.path().join("cli/settings.json"),
            "{\"account\":{\"id\":1}}",
        )
        .unwrap();
        crate::isolation::prepare(&config).unwrap();
        let merged: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join("cli/settings.json")).unwrap())
                .unwrap();
        assert_eq!(merged["account"]["id"], 1);
        assert_eq!(merged["projects"][root.as_str()]["trusted"], true);
        let escape = text.replace("path: settings.json", "path: ../settings.json");
        assert!(check(&escape).unwrap_err().contains("relative path"));
    }

    const WRITES: &str = "write_tools:
  deny:
    - mcp__account_chat__send_*
    - mcp__account_chat__schedule_*
    - mcp__tracker__create_*
  allow_in:
    watch:inbox.poll: [mcp__account_chat__send_*]
    watch:inbox.action.explain: [mcp__tracker__create_*]
    action:reply: [mcp__account_chat__send_*]
tracks:
  listen: 127.0.0.1:8651
  connectors: [\"mcp__account_chat__*\"]
";

    fn flag(argv: &[String], name: &str) -> Vec<String> {
        argv.iter()
            .position(|arg| arg == name)
            .map(|index| {
                argv[index + 1]
                    .split(',')
                    .filter(|part| !part.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn write_tools_are_denied_everywhere_except_declared_phases() {
        let text = format!(
            "{}{}{CONNECTORS}{WRITES}",
            BASE.replace(
                "      - [\"--allow\", \"{allowed_tools}\"]\n",
                "      - [\"--allow\", \"{allowed_tools}\"]\n      - [\"--deny\", \"{denied_tools}\"]\n",
            ),
            watch(
                "      - { id: explain, label: Explain, prompt: Explain. }\n    connectors: [\"mcp__account_chat__*\"]\n"
            )
        );
        let config = check(&text).unwrap();
        let send = "mcp__account_chat__send_*";
        let schedule = "mcp__account_chat__schedule_*";
        let create = "mcp__tracker__create_*";
        let everything = vec![send.to_owned(), schedule.to_owned(), create.to_owned()];
        for channel in ["chat", "watch-inbox", "tracks"] {
            assert_eq!(
                flag(&rendered(&config, channel), "--deny"),
                everything,
                "{channel}"
            );
        }
        assert!(!config.channels.contains_key("watch-inbox.action.draft"));
        assert!(!config.channels.contains_key("watch-inbox.followup"));
        let cases = [
            ("watch-inbox.poll", vec![schedule, create], send),
            ("watch-inbox.action.explain", vec![send, schedule], create),
            ("watch-inbox.action.reply", vec![schedule, create], send),
            ("tracks.action.reply", vec![schedule, create], send),
        ];
        for (channel, denied, granted) in cases {
            let argv = rendered(&config, channel);
            assert_eq!(flag(&argv, "--deny"), denied, "{channel}");
            assert!(
                flag(&argv, "--allow").contains(&granted.to_owned()),
                "{channel}"
            );
        }
        assert!(
            flag(&rendered(&config, "chat"), "--allow")
                .contains(&crate::tracks::TOOL_PATTERN.to_owned())
        );
        let watch = &config.watches[0];
        assert_eq!(watch.poll_channel(), "watch-inbox.poll");
        assert_eq!(watch.followup_channel(), "watch-inbox");
        assert_eq!(watch.action_channel("draft"), "watch-inbox");
        assert_eq!(
            watch.action_channel("explain"),
            "watch-inbox.action.explain"
        );
    }

    #[test]
    fn the_overlay_adds_write_tools_and_bad_scopes_are_rejected() {
        let config = check(&format!("{BASE}{}", watch(""))).unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut overlay = crate::overlay::Overlay::default();
        overlay.write_tools.deny.push("mcp__mail__send_*".into());
        overlay
            .write_tools
            .allow_in
            .insert("watch:inbox.poll".into(), vec!["mcp__mail__send_*".into()]);
        let merged = crate::overlay::merge(&config, root.path(), &overlay).unwrap();
        assert!(merged.channels.contains_key("watch-inbox.poll"));
        assert_eq!(
            merged.write_tools.deny,
            vec!["mcp__mail__send_*".to_owned()]
        );
        let bad = format!(
            "{BASE}{}write_tools:\n  allow_in:\n    everywhere: [x]\n",
            watch("")
        );
        assert!(check(&bad).unwrap_err().contains("allow_in"));
        let reserved = watch("").replace("id: draft", "id: reply");
        assert!(
            check(&format!("{BASE}{reserved}"))
                .unwrap_err()
                .contains("action id")
        );
    }
}
