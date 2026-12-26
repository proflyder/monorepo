use std::path::Path;

use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};

use crate::agent::Agent;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    pub name: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub content: ContentKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum ContentKind {
    Tree { strip: String, into: String },
    Member { member: String, into: String },
    File { into: String },
}

impl ContentKind {
    #[must_use]
    pub fn target(&self) -> &str {
        match self {
            Self::Tree { into, .. } | Self::Member { into, .. } | Self::File { into } => into,
        }
    }
}

#[must_use]
pub fn belongs_to(component: &Component, agents: &[Agent]) -> bool {
    Agent::owner_of(&component.name).is_none_or(|agent| agents.contains(&agent))
}

pub fn chosen<'a>(
    components: &'a [Component],
    agents: &[Agent],
) -> impl Iterator<Item = &'a Component> {
    components
        .iter()
        .filter(|component| belongs_to(component, agents))
}

pub fn load(path: &Path) -> anyhow::Result<Vec<Component>> {
    let text = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    parse(&text).with_context(|| format!("invalid {}", path.display()))
}

pub fn parse(text: &[u8]) -> anyhow::Result<Vec<Component>> {
    let components: Vec<Component> = serde_json::from_slice(text)?;
    check(&components)?;
    Ok(components)
}

pub fn check(components: &[Component]) -> anyhow::Result<()> {
    ensure!(!components.is_empty(), "no components");
    for component in components {
        let name = &component.name;
        ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit()),
            "{name:?} is not a component name"
        );
        ensure!(
            component.url.starts_with("https://") && component.url.contains(&component.version),
            "{name}: the URL must use https and contain the version"
        );
        ensure!(
            component.sha256.len() == 64
                && component
                    .sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
            "{name}: sha256 is not a digest"
        );
    }
    for agent in Agent::ALL {
        let mut versions = components
            .iter()
            .filter(|component| Agent::owner_of(&component.name) == Some(agent))
            .map(|component| &component.version);
        let first = versions.next();
        ensure!(
            versions.all(|version| Some(version) == first),
            "{agent}: its components have different versions"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pinned_components_are_valid() {
        let components = parse(include_bytes!("../../../../components.json")).expect("components");
        let names: Vec<_> = components.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, ["t3", "claude", "codex", "codexcodemodehost"]);
    }

    #[test]
    fn a_program_and_its_helper_have_one_version() {
        let mut components =
            parse(include_bytes!("../../../../components.json")).expect("components");
        let helper = components
            .iter_mut()
            .find(|item| item.name == "codexcodemodehost")
            .expect("helper");
        helper.url = helper.url.replace(&helper.version, "0.0.1");
        helper.version = "0.0.1".to_owned();
        let error = check(&components).expect_err("different versions");
        assert!(error.to_string().starts_with("codex: "), "{error}");
    }

    #[test]
    fn a_component_belongs_to_one_agent_or_to_all() {
        let components = parse(include_bytes!("../../../../components.json")).expect("components");
        let names = |agents: &[Agent]| -> Vec<_> {
            chosen(&components, agents)
                .map(|item| item.name.as_str())
                .collect()
        };
        assert_eq!(names(&[Agent::Claude]), ["t3", "claude"]);
        assert_eq!(names(&[Agent::Codex]), ["t3", "codex", "codexcodemodehost"]);
        assert_eq!(names(&Agent::ALL).len(), components.len());
    }

    #[test]
    fn floating_or_unpinned_downloads_are_refused() {
        let digest = "a".repeat(64);
        let item = |url: &str, sha256: &str| {
            format!(
                r#"[{{"name":"a","version":"1.0","url":"{url}","sha256":"{sha256}","content":{{"file":{{"into":"bin/a"}}}}}}]"#
            )
        };
        assert!(parse(item("https://example.com/1.0/a", &digest).as_bytes()).is_ok());
        for text in [
            "[]".to_owned(),
            item("http://example.com/1.0/a", &digest),
            item("https://example.com/latest/a", &digest),
            item("https://example.com/1.0/a", "abc"),
            item("https://example.com/1.0/a", &"A".repeat(64)),
        ] {
            assert!(parse(text.as_bytes()).is_err(), "{text}");
        }
    }
}
