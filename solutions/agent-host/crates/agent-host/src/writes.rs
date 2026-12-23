use std::collections::BTreeMap;

use serde::Deserialize;

use crate::policy::matches;

pub const WATCH_SCOPE: &str = "watch:";
pub const ACTION_SCOPE: &str = "action:";
pub const POLL: &str = "poll";
pub const FOLLOWUP: &str = "followup";
pub const ACTION: &str = "action";
pub const REPLY_ACTION: &str = "reply";

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteTools {
    #[serde(default)]
    pub deny: Vec<String>,
    #[serde(default)]
    pub allow_in: BTreeMap<String, Vec<String>>,
}

#[must_use]
pub fn watch_phase_scope(watch: &str, phase: &str) -> String {
    format!("{WATCH_SCOPE}{watch}.{phase}")
}

#[must_use]
pub fn action_scopes(owner: &str, action: &str) -> Vec<String> {
    vec![
        format!("{ACTION_SCOPE}{action}"),
        format!("{WATCH_SCOPE}{owner}.{ACTION}.{action}"),
    ]
}

fn overlaps(left: &str, right: &str) -> bool {
    matches(left, right) || matches(right, left)
}

impl WriteTools {
    pub fn merge(&mut self, other: &Self) {
        self.deny.extend(other.deny.iter().cloned());
        for (scope, patterns) in &other.allow_in {
            self.allow_in
                .entry(scope.clone())
                .or_default()
                .extend(patterns.iter().cloned());
        }
    }

    #[must_use]
    pub fn grants(&self, scopes: &[String]) -> Vec<String> {
        scopes
            .iter()
            .filter_map(|scope| self.allow_in.get(scope))
            .flatten()
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn has_grants(&self, scopes: &[String]) -> bool {
        !self.grants(scopes).is_empty()
    }

    #[must_use]
    pub fn denied_in(&self, scopes: &[String]) -> Vec<String> {
        let grants = self.grants(scopes);
        self.deny
            .iter()
            .filter(|pattern| !grants.iter().any(|grant| overlaps(pattern, grant)))
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn is_write(&self, tool: &str) -> bool {
        self.deny.iter().any(|pattern| matches(pattern, tool))
    }

    pub fn check(&self) -> Result<(), String> {
        if self
            .deny
            .iter()
            .chain(self.allow_in.values().flatten())
            .any(|pattern| pattern.trim().is_empty())
        {
            return Err("write_tools: tool patterns must not be empty".into());
        }
        for scope in self.allow_in.keys() {
            if !valid_scope(scope) {
                return Err(format!(
                    "write_tools.allow_in: {scope:?} must be watch:<id>.poll, watch:<id>.followup, watch:<id>.action.<action> or action:<action>"
                ));
            }
        }
        Ok(())
    }
}

fn valid_scope(scope: &str) -> bool {
    let word = |text: &str, extra: char| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == extra)
    };
    if let Some(action) = scope.strip_prefix(ACTION_SCOPE) {
        return word(action, '_');
    }
    let Some(rest) = scope.strip_prefix(WATCH_SCOPE) else {
        return false;
    };
    let Some((watch, phase)) = rest.split_once('.') else {
        return false;
    };
    word(watch, '-')
        && (phase == POLL
            || phase == FOLLOWUP
            || phase
                .strip_prefix(ACTION)
                .and_then(|tail| tail.strip_prefix('.'))
                .is_some_and(|action| word(action, '_')))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> WriteTools {
        let mut allow_in = BTreeMap::new();
        allow_in.insert(
            "watch:inbox.poll".to_owned(),
            vec!["mcp__mail__send_message".to_owned()],
        );
        allow_in.insert(
            "action:reply".to_owned(),
            vec!["mcp__mail__send_*".to_owned()],
        );
        WriteTools {
            deny: vec![
                "mcp__mail__send_*".to_owned(),
                "mcp__mail__schedule_*".to_owned(),
            ],
            allow_in,
        }
    }

    #[test]
    fn a_grant_lifts_only_the_deny_patterns_it_overlaps() {
        let tools = tools();
        assert_eq!(tools.denied_in(&[]), tools.deny);
        assert_eq!(
            tools.denied_in(&[watch_phase_scope("inbox", POLL)]),
            vec!["mcp__mail__schedule_*".to_owned()]
        );
        assert_eq!(
            tools.denied_in(&[watch_phase_scope("inbox", FOLLOWUP)]),
            tools.deny
        );
        assert_eq!(
            tools.denied_in(&action_scopes("other", REPLY_ACTION)),
            vec!["mcp__mail__schedule_*".to_owned()]
        );
    }

    #[test]
    fn scopes_are_checked() {
        let mut tools = tools();
        assert!(tools.check().is_ok());
        for scope in [
            "watch:inbox.action.draft",
            "watch:inbox.followup",
            "action:reply",
        ] {
            tools
                .allow_in
                .insert(scope.to_owned(), vec!["x".to_owned()]);
            assert!(tools.check().is_ok(), "{scope}");
        }
        for scope in ["watch:inbox", "watch:Inbox.poll", "everywhere", "action:"] {
            let mut bad = tools.clone();
            bad.allow_in.insert(scope.to_owned(), vec!["x".to_owned()]);
            assert!(bad.check().is_err(), "{scope}");
        }
        tools.deny.push(" ".to_owned());
        assert!(tools.check().is_err());
    }
}
