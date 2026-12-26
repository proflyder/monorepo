use std::collections::BTreeMap;
use std::path::Path;

use hub_protocol::contract::MAX_LIST_ENTRIES;
use serde::Deserialize;

use crate::account::Account;
use crate::private_file::read_owned_by;
use crate::t3::{Mode, ProjectId};

const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_ALIAS_CHARS: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum AllowListError {
    #[error("the allow list cannot be read: {}", .0.kind())]
    Unreadable(#[from] std::io::Error),
    #[error("the allow list is not valid JSON of the expected shape")]
    Malformed,
    #[error("the allow list must have 1 to {MAX_LIST_ENTRIES} targets")]
    Size,
    #[error("a target has a bad alias, project, provider, model or effort")]
    Target,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effort {
    pub option: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    project: String,
    provider: String,
    model: String,
    effort: Option<Effort>,
    mode: Mode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    targets: BTreeMap<String, Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub project: ProjectId,
    pub provider: String,
    pub model: String,
    pub effort: Option<Effort>,
    pub mode: Mode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllowList {
    targets: BTreeMap<String, Target>,
    widest: Mode,
}

impl AllowList {
    pub fn read(path: &Path, owner: Account) -> Result<Self, AllowListError> {
        Self::parse(&read_owned_by(path, owner, MAX_FILE_BYTES)?)
    }

    pub fn parse(content: &[u8]) -> Result<Self, AllowListError> {
        let file: File = serde_json::from_slice(content).map_err(|_| AllowListError::Malformed)?;
        if file.targets.len() > MAX_LIST_ENTRIES {
            return Err(AllowListError::Size);
        }
        let targets = file
            .targets
            .into_iter()
            .map(|(alias, entry)| Some((valid_alias(alias)?, entry.target()?)))
            .collect::<Option<BTreeMap<_, _>>>()
            .ok_or(AllowListError::Target)?;
        let widest = targets
            .values()
            .map(|target| target.mode)
            .max()
            .ok_or(AllowListError::Size)?;
        Ok(Self { targets, widest })
    }

    #[must_use]
    pub fn target(&self, alias: &str) -> Option<&Target> {
        self.targets.get(alias)
    }

    pub fn aliases(&self) -> impl Iterator<Item = &str> {
        self.targets.keys().map(String::as_str)
    }

    #[must_use]
    pub const fn widest_mode(&self) -> Mode {
        self.widest
    }
}

impl Entry {
    fn target(self) -> Option<Target> {
        let named = |text: &str| ProjectId::parse(text).is_some();
        let effort_named = self
            .effort
            .as_ref()
            .is_none_or(|effort| named(&effort.option) && named(&effort.value));
        if !named(&self.provider) || !named(&self.model) || !effort_named {
            return None;
        }
        Some(Target {
            project: ProjectId::parse(&self.project)?,
            provider: self.provider,
            model: self.model,
            effort: self.effort,
            mode: self.mode,
        })
    }
}

fn valid_alias(alias: String) -> Option<String> {
    let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    let valid = (1..=MAX_ALIAS_CHARS).contains(&alias.len()) && alias.bytes().all(allowed);
    valid.then_some(alias)
}

#[cfg(test)]
mod tests {
    use hub_testing::PrivateDirectory;
    use serde_json::{Value, json};

    use super::*;
    use crate::account::{ADMINISTRATOR, own_account};
    use crate::private_file::replace_private;

    fn entry() -> Value {
        json!({
            "project": "p-1", "provider": "claude", "model": "m",
            "effort": { "option": "effort", "value": "low" }, "mode": "auto-accept-edits",
        })
    }

    fn parse(targets: &Value) -> Result<AllowList, AllowListError> {
        AllowList::parse(json!({ "targets": targets }).to_string().as_bytes())
    }

    #[test]
    fn the_widest_mode_decides_the_access() {
        let mut wide = entry();
        wide["mode"] = json!("auto");
        let list = parse(&json!({ "home": entry(), "lab": wide })).expect("list");
        assert_eq!(list.aliases().collect::<Vec<_>>(), ["home", "lab"]);
        assert_eq!(list.widest_mode(), Mode::Auto);
        assert!(list.target("other").is_none());
    }

    #[test]
    fn unknown_fields_full_access_and_bad_names_are_refused() {
        for (field, value) in [
            ("mode", json!("full-access")),
            ("workspace", json!("root")),
            ("project", json!("")),
            ("model", json!("two words")),
            ("effort", json!({ "option": "", "value": "low" })),
        ] {
            let mut bad = entry();
            bad[field] = value;
            assert!(parse(&json!({ "home": bad })).is_err(), "{field}");
        }
        for alias in ["", "Home", "a b", &"a".repeat(MAX_ALIAS_CHARS + 1)] {
            assert!(parse(&json!({ alias: entry() })).is_err(), "{alias:?}");
        }
        assert!(matches!(parse(&json!({})), Err(AllowListError::Size)));
    }

    #[test]
    fn a_list_others_can_change_is_refused() {
        let folder = PrivateDirectory::new();
        let path = folder.path().join("targets.json");
        let content = json!({ "targets": { "home": entry() } }).to_string();
        replace_private(&path, content.as_bytes()).expect("write");
        let user = own_account().expect("account");
        assert!(AllowList::read(&path, user).is_ok());
        assert!(AllowList::read(&path, ADMINISTRATOR).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;

            let open = std::fs::Permissions::from_mode(0o666);
            std::fs::set_permissions(&path, open).expect("mode");
            assert!(AllowList::read(&path, user).is_err());
        }
    }
}
