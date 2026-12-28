use std::path::{Path, PathBuf};

use agent_work::{AgentChoice, Target};
use mcp_gateway::domain::catalog::Catalog;
use mcp_gateway::spawn::{ResolveError, Resolver};

fn repo_path(relative: &str) -> PathBuf {
    let candidate = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .join(relative);
    if candidate.exists() {
        return candidate;
    }
    PathBuf::from(relative)
}

const DEPLOY_DIR: &str = "projects/home/kubernetes/mcp-gateway/manifests";

#[test]
fn tracked_catalog_loads_with_the_real_validator() {
    let path = repo_path(&format!("{DEPLOY_DIR}/catalog.yaml"));
    let data = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    Catalog::parse(&data)
        .unwrap_or_else(|error| panic!("tracked catalog {} is invalid: {error}", path.display()));
}

fn tracked_names() -> Resolver {
    let path = repo_path(&format!("{DEPLOY_DIR}/agent-names.yaml"));
    Resolver::load(&path.to_string_lossy()).expect("agent names")
}

#[test]
fn owner_words_reach_the_tracked_projects() {
    let resolver = tracked_names();
    let live: Vec<Target> = ["monorepo", "english-notes", "site", "desktop"]
        .into_iter()
        .map(|id| Target {
            id: id.to_owned(),
            name: id.to_owned(),
            agents: Vec::new(),
        })
        .collect();
    for (spoken, name) in [
        ("монорепа", "monorepo"),
        ("монорепе", "monorepo"),
        ("монорепу", "monorepo"),
        ("манарепа", "monorepo"),
        ("станции", "monorepo"),
        ("yandex station lab", "monorepo"),
        ("блямба", "monorepo"),
        ("блямбу", "monorepo"),
        ("bulb", "monorepo"),
        ("сайт", "site"),
        ("сайте", "site"),
        ("рабочем столе", "desktop"),
        ("десктопе", "desktop"),
        ("компе", "desktop"),
        ("компьютере", "desktop"),
        ("английских заметках", "english-notes"),
    ] {
        let target = resolver.target(&live, spoken).expect(spoken);
        assert_eq!(target.id, name, "{spoken}");
        assert_eq!(resolver.agent(target, "", ""), Ok(AgentChoice::default()));
    }
    for spoken in ["работа", "погода", "станок", "монолит", "кухня"] {
        assert_eq!(
            resolver.target(&live, spoken).err(),
            Some(ResolveError::TargetNotFound),
            "{spoken}"
        );
    }
}

#[test]
fn a_duplicate_service_id_is_rejected() {
    let broken = r#"
overview: broken
services:
  - id: duplicate
    aliases: {en: [one]}
    kind: external
    logs: {source: none}
    restart: {allowed: false}
  - id: duplicate
    aliases: {en: [two]}
    kind: external
    logs: {source: none}
    restart: {allowed: false}
"#;
    let error = Catalog::parse(broken).expect_err("a duplicate id must be rejected");
    assert!(
        error.to_string().contains("duplicate"),
        "expected a duplicate-id error, got {error}"
    );
}

#[test]
fn a_target_without_aliases_is_rejected() {
    let broken = r#"
targets:
  - id: example
    aliases: []
"#;
    let error = Resolver::parse(broken.as_bytes()).expect_err("aliases are required");
    assert!(
        error.contains("no aliases"),
        "expected an alias error, got {error}"
    );
}
