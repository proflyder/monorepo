use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;

use crate::protocol::DesiredFile;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub glob: String,
    pub paths: Vec<String>,
    pub reload: Vec<String>,
    pub restart: bool,
    pub verify: Option<ReloadCheck>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyKind {
    Entities,
    Services,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadCheck {
    pub kind: VerifyKind,
    pub domain: String,
    pub names: Vec<String>,
    pub reload: Vec<String>,
}

impl ReloadCheck {
    #[must_use]
    pub fn qualified(&self, name: &str) -> String {
        format!("{}.{name}", self.domain)
    }
}

#[derive(Debug, Clone)]
pub struct Plan {
    entries: Vec<Entry>,
    by_path: BTreeMap<String, usize>,
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("read manifest {path}: {source}")]
    Read {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("parse manifest: {0}")]
    Parse(String),
    #[error("manifest contains no file entries")]
    Empty,
    #[error("invalid glob {glob}: {reason}")]
    InvalidGlob { glob: String, reason: String },
    #[error("glob {0} matched no desired file")]
    EmptyGlob(String),
    #[error("desired file {0} is not covered by the manifest")]
    Uncovered(String),
    #[error("desired file {0} is covered by more than one manifest entry")]
    Overlapping(String),
    #[error("invalid reload service {0}")]
    InvalidReload(String),
    #[error("invalid verify for glob {glob}: {reason}")]
    InvalidVerify { glob: String, reason: String },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    files: Vec<RawEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    glob: String,
    #[serde(default)]
    reload: Vec<String>,
    #[serde(default)]
    restart: bool,
    #[serde(default)]
    verify: Option<RawVerify>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVerify {
    #[serde(default)]
    entities: Option<String>,
    #[serde(default)]
    services: Option<String>,
}

impl Plan {
    pub fn load(
        path: &Path,
        desired: &BTreeMap<String, DesiredFile>,
    ) -> Result<Self, ManifestError> {
        let content = std::fs::read_to_string(path).map_err(|source| ManifestError::Read {
            path: path.display().to_string(),
            source,
        })?;
        Self::parse(&content, desired)
    }

    pub fn parse(
        content: &str,
        desired: &BTreeMap<String, DesiredFile>,
    ) -> Result<Self, ManifestError> {
        let raw: RawManifest = serde_saphyr::from_str(content)
            .map_err(|error| ManifestError::Parse(error.to_string()))?;
        if raw.files.is_empty() {
            return Err(ManifestError::Empty);
        }
        let mut entries = Vec::with_capacity(raw.files.len());
        let mut by_path: BTreeMap<String, usize> = BTreeMap::new();
        for (index, raw_entry) in raw.files.into_iter().enumerate() {
            validate_glob(&raw_entry.glob)?;
            for service in &raw_entry.reload {
                validate_reload(service)?;
            }
            let paths: Vec<String> = desired
                .keys()
                .filter(|path| glob_matches(&raw_entry.glob, path))
                .cloned()
                .collect();
            if paths.is_empty() {
                return Err(ManifestError::EmptyGlob(raw_entry.glob));
            }
            for path in &paths {
                if by_path.insert(path.clone(), index).is_some() {
                    return Err(ManifestError::Overlapping(path.clone()));
                }
            }
            let verify = match raw_entry.verify {
                Some(raw_verify) => Some(reload_check(
                    &raw_entry.glob,
                    raw_verify,
                    &raw_entry.reload,
                    &paths,
                    desired,
                )?),
                None => None,
            };
            entries.push(Entry {
                glob: raw_entry.glob,
                paths,
                reload: raw_entry.reload,
                restart: raw_entry.restart,
                verify,
            });
        }
        for path in desired.keys() {
            if !by_path.contains_key(path) {
                return Err(ManifestError::Uncovered(path.clone()));
            }
        }
        Ok(Self { entries, by_path })
    }

    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    #[must_use]
    pub fn entry_for(&self, path: &str) -> Option<&Entry> {
        self.by_path.get(path).map(|index| &self.entries[*index])
    }

    #[must_use]
    pub fn reload_services(&self, changed: &BTreeSet<String>) -> Vec<String> {
        let mut services = Vec::new();
        for entry in &self.entries {
            if !entry.paths.iter().any(|path| changed.contains(path)) {
                continue;
            }
            for service in &entry.reload {
                if !services.contains(service) {
                    services.push(service.clone());
                }
            }
        }
        services
    }

    #[must_use]
    pub fn reload_checks(&self, changed: &BTreeSet<String>) -> Vec<ReloadCheck> {
        self.entries
            .iter()
            .filter(|entry| entry.paths.iter().any(|path| changed.contains(path)))
            .filter_map(|entry| entry.verify.clone())
            .collect()
    }

    #[must_use]
    pub fn needs_restart(&self, changed: &BTreeSet<String>) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.restart && entry.paths.iter().any(|path| changed.contains(path)))
    }
}

fn validate_glob(glob: &str) -> Result<(), ManifestError> {
    let invalid = |reason: &str| ManifestError::InvalidGlob {
        glob: glob.to_owned(),
        reason: reason.to_owned(),
    };
    if glob.is_empty() {
        return Err(invalid("empty"));
    }
    if glob.starts_with('/') || glob.contains("..") || glob.contains('\\') {
        return Err(invalid("must be a relative glob without .."));
    }
    if glob.chars().any(|character| {
        !(character.is_ascii_lowercase()
            || character.is_ascii_digit()
            || matches!(character, '_' | '.' | '/' | '*' | '?'))
    }) {
        return Err(invalid("unexpected character"));
    }
    Ok(())
}

fn reload_check(
    glob: &str,
    raw: RawVerify,
    reload: &[String],
    paths: &[String],
    desired: &BTreeMap<String, DesiredFile>,
) -> Result<ReloadCheck, ManifestError> {
    let invalid = |reason: &str| ManifestError::InvalidVerify {
        glob: glob.to_owned(),
        reason: reason.to_owned(),
    };
    let (kind, domain) = match (raw.entities, raw.services) {
        (Some(domain), None) => (VerifyKind::Entities, domain),
        (None, Some(domain)) => (VerifyKind::Services, domain),
        _ => return Err(invalid("set exactly one of entities or services")),
    };
    if !is_identifier(&domain) {
        return Err(invalid("domain must be [a-z0-9_]+"));
    }
    if reload.is_empty() {
        return Err(invalid("verify needs at least one reload service"));
    }
    let mut names = BTreeSet::new();
    for path in paths {
        if let Some(file) = desired.get(path) {
            names.extend(top_level_keys(&file.content));
        }
    }
    Ok(ReloadCheck {
        kind,
        domain,
        names: names.into_iter().collect(),
        reload: reload.to_vec(),
    })
}

#[must_use]
pub fn top_level_keys(content: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(content)
        .lines()
        .filter_map(|line| {
            let (key, rest) = line.split_once(':')?;
            let key = key.trim_end();
            (is_identifier(key) && (rest.is_empty() || rest.starts_with([' ', '\t'])))
                .then(|| key.to_owned())
        })
        .collect()
}

fn is_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
        })
}

fn validate_reload(service: &str) -> Result<(), ManifestError> {
    let valid = service.split_once('.').is_some_and(|(domain, action)| {
        !domain.is_empty()
            && !action.is_empty()
            && domain.chars().all(|character| {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
            })
            && action.chars().all(|character| {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
            })
    });
    if valid {
        Ok(())
    } else {
        Err(ManifestError::InvalidReload(service.to_owned()))
    }
}

fn glob_matches(glob: &str, path: &str) -> bool {
    let glob_segments: Vec<&str> = glob.split('/').collect();
    let path_segments: Vec<&str> = path.split('/').collect();
    glob_segments.len() == path_segments.len()
        && glob_segments
            .iter()
            .zip(&path_segments)
            .all(|(glob, path)| segment_matches(glob, path))
}

fn segment_matches(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    segment_matches_chars(&pattern, &text)
}

fn segment_matches_chars(pattern: &[char], text: &[char]) -> bool {
    if pattern.is_empty() {
        return text.is_empty();
    }
    if text.is_empty() {
        return pattern.iter().all(|character| *character == '*');
    }
    match pattern[0] {
        '*' => {
            if pattern.len() == 1 {
                return true;
            }
            (0..=text.len()).any(|index| segment_matches_chars(&pattern[1..], &text[index..]))
        }
        '?' => segment_matches_chars(&pattern[1..], &text[1..]),
        character => character == text[0] && segment_matches_chars(&pattern[1..], &text[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::sha256_hex;

    fn desired(paths: &[&str]) -> BTreeMap<String, DesiredFile> {
        paths
            .iter()
            .map(|path| {
                let content = path.as_bytes().to_vec();
                (
                    (*path).to_owned(),
                    DesiredFile {
                        sha256: sha256_hex(&content),
                        content,
                    },
                )
            })
            .collect()
    }

    const MANIFEST: &str = r#"
files:
  - glob: "scripts.yaml"
    reload: ["script.reload"]
  - glob: "custom_sentences/ru/*.yaml"
    reload: ["conversation.reload"]
  - glob: "shell_commands.yaml"
    restart: true
"#;

    #[test]
    fn a_manifest_binds_every_desired_file() {
        let desired = desired(&[
            "custom_sentences/ru/station_alarm.yaml",
            "shell_commands.yaml",
            "scripts.yaml",
        ]);
        let plan = Plan::parse(MANIFEST, &desired).expect("plan");
        assert_eq!(plan.entries().len(), 3);
        assert_eq!(
            plan.entries()[1].paths,
            vec!["custom_sentences/ru/station_alarm.yaml".to_owned()]
        );
        assert!(plan.needs_restart(&BTreeSet::from(["shell_commands.yaml".to_owned()])));
        assert!(!plan.needs_restart(&BTreeSet::from(["scripts.yaml".to_owned()])));
    }

    #[test]
    fn reload_services_are_distinct_and_ordered() {
        let desired = desired(&["scripts.yaml", "automations.yaml", "shell_commands.yaml"]);
        let plan = Plan::parse(
            r#"
files:
  - glob: "scripts.yaml"
    reload: ["script.reload", "automation.reload"]
  - glob: "automations.yaml"
    reload: ["automation.reload"]
  - glob: "shell_commands.yaml"
    restart: true
"#,
            &desired,
        )
        .expect("plan");
        let changed = BTreeSet::from(["automations.yaml".to_owned(), "scripts.yaml".to_owned()]);
        assert_eq!(
            plan.reload_services(&changed),
            vec!["script.reload".to_owned(), "automation.reload".to_owned()]
        );
    }

    fn desired_with(files: &[(&str, &str)]) -> BTreeMap<String, DesiredFile> {
        files
            .iter()
            .map(|(path, content)| {
                (
                    (*path).to_owned(),
                    DesiredFile {
                        sha256: sha256_hex(content.as_bytes()),
                        content: content.as_bytes().to_vec(),
                    },
                )
            })
            .collect()
    }

    #[test]
    fn verify_names_come_from_top_level_keys() {
        let desired = desired_with(&[
            (
                "scripts.yaml",
                "music_queue_build:\n  alias: Queue\n  sequence: []\nother_script:\n  sequence:\n    - stop: \"x\"\n",
            ),
            (
                "rest_commands.yaml",
                "spotify_token:\n  url: http://192.0.2.1\n  payload: !secret spotify_token_payload\n",
            ),
            ("automations.yaml", "[]\n"),
        ]);
        let plan = Plan::parse(
            r#"
files:
  - glob: "scripts.yaml"
    reload: ["script.reload"]
    verify: { entities: "script" }
  - glob: "rest_commands.yaml"
    reload: ["rest_command.reload"]
    verify: { services: "rest_command" }
  - glob: "automations.yaml"
    reload: ["automation.reload"]
"#,
            &desired,
        )
        .expect("plan");
        let checks = plan.reload_checks(&BTreeSet::from([
            "scripts.yaml".to_owned(),
            "rest_commands.yaml".to_owned(),
            "automations.yaml".to_owned(),
        ]));
        assert_eq!(
            checks,
            vec![
                ReloadCheck {
                    kind: VerifyKind::Entities,
                    domain: "script".to_owned(),
                    names: vec!["music_queue_build".to_owned(), "other_script".to_owned()],
                    reload: vec!["script.reload".to_owned()],
                },
                ReloadCheck {
                    kind: VerifyKind::Services,
                    domain: "rest_command".to_owned(),
                    names: vec!["spotify_token".to_owned()],
                    reload: vec!["rest_command.reload".to_owned()],
                },
            ]
        );
        assert!(
            plan.reload_checks(&BTreeSet::from(["automations.yaml".to_owned()]))
                .is_empty()
        );
    }

    #[test]
    fn an_invalid_verify_is_rejected() {
        let desired = desired_with(&[("scripts.yaml", "a:\n  sequence: []\n")]);
        for manifest in [
            "files:\n  - glob: \"scripts.yaml\"\n    reload: [\"script.reload\"]\n    verify: {}\n",
            "files:\n  - glob: \"scripts.yaml\"\n    reload: [\"script.reload\"]\n    verify: { entities: \"script\", services: \"script\" }\n",
            "files:\n  - glob: \"scripts.yaml\"\n    reload: [\"script.reload\"]\n    verify: { entities: \"Script\" }\n",
            "files:\n  - glob: \"scripts.yaml\"\n    verify: { entities: \"script\" }\n",
        ] {
            assert!(
                matches!(
                    Plan::parse(manifest, &desired),
                    Err(ManifestError::InvalidVerify { .. })
                ),
                "{manifest}"
            );
        }
    }

    #[test]
    fn an_empty_manifest_is_rejected() {
        assert!(matches!(
            Plan::parse("files: []\n", &desired(&["scripts.yaml"])),
            Err(ManifestError::Empty)
        ));
    }

    #[test]
    fn an_uncovered_or_overlapping_file_is_rejected() {
        let uncovered = Plan::parse(
            r#"
files:
  - glob: "scripts.yaml"
"#,
            &desired(&["scripts.yaml", "shell_commands.yaml"]),
        );
        assert!(
            matches!(uncovered, Err(ManifestError::Uncovered(path)) if path == "shell_commands.yaml")
        );

        let overlapping = Plan::parse(
            r#"
files:
  - glob: "*.yaml"
  - glob: "scripts.yaml"
"#,
            &desired(&["scripts.yaml"]),
        );
        assert!(
            matches!(overlapping, Err(ManifestError::Overlapping(path)) if path == "scripts.yaml")
        );
    }

    #[test]
    fn denied_and_escaping_globs_are_rejected() {
        for glob in [
            "../scripts.yaml",
            "/etc/passwd",
            "configuration.yaml",
            "custom_sentences/ru/../x.yaml",
        ] {
            let result = Plan::parse(
                &format!("files:\n  - glob: \"{glob}\"\n"),
                &desired(&["scripts.yaml"]),
            );
            assert!(result.is_err(), "{glob} must be rejected");
        }
    }

    #[test]
    fn a_denied_file_can_never_be_desired() {
        let result = Plan::parse(
            "files:\n  - glob: \"secrets.yaml\"\n",
            &desired(&["scripts.yaml"]),
        );
        assert!(matches!(result, Err(ManifestError::EmptyGlob(_))));
    }

    #[test]
    fn invalid_reload_services_are_rejected() {
        let result = Plan::parse(
            "files:\n  - glob: \"scripts.yaml\"\n    reload: [\"reload\"]\n",
            &desired(&["scripts.yaml"]),
        );
        assert!(matches!(result, Err(ManifestError::InvalidReload(_))));
    }

    #[test]
    fn globs_do_not_cross_segments() {
        assert!(glob_matches(
            "custom_sentences/ru/*.yaml",
            "custom_sentences/ru/a.yaml"
        ));
        assert!(!glob_matches(
            "custom_sentences/*/a.yaml",
            "custom_sentences/ru/sub/a.yaml"
        ));
        assert!(!glob_matches("*.yaml", "custom_sentences/ru/a.yaml"));
        assert!(glob_matches("station_*.yaml", "station_alarm.yaml"));
    }
}
