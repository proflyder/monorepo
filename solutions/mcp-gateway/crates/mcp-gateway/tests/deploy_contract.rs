use std::path::{Path, PathBuf};

use mcp_gateway::bb::{
    BbResolver, Model, PROFILE_PERSONAL, Provider, ResolveError, Target, Targets,
};
use mcp_gateway::domain::catalog::Catalog;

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

#[test]
fn tracked_bb_targets_load_with_the_real_validator() {
    let path = repo_path(&format!("{DEPLOY_DIR}/bb-targets.yaml"));
    let data = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    BbResolver::parse(data.as_bytes()).unwrap_or_else(|error| {
        panic!("tracked bb targets {} are invalid: {error}", path.display())
    });
}

fn live_project(id: &str, name: &str) -> Target {
    Target {
        project_id: id.to_owned(),
        name: name.to_owned(),
        profile: PROFILE_PERSONAL.to_owned(),
        providers: vec![Provider {
            provider_id: "claude-code".to_owned(),
            models: vec![Model {
                model: "claude-opus-5-6".to_owned(),
                reasoning_levels: vec!["low".to_owned()],
                ..Model::default()
            }],
            ..Provider::default()
        }],
        ..Target::default()
    }
}

#[test]
fn owner_words_reach_the_tracked_projects() {
    let path = repo_path(&format!("{DEPLOY_DIR}/bb-targets.yaml"));
    let resolver = BbResolver::load(&path.to_string_lossy()).expect("targets");
    let live = Targets {
        projects: vec![
            live_project("${BB_PROJECT_STATION_LAB}", "Monorepo"),
            live_project("${BB_PROJECT_ENGLISH_NOTES}", "english-learning-notes"),
            live_project("proj_desktop", "Desktop"),
            live_project("proj_site", "someone.github.io"),
        ],
    };
    for (spoken, name) in [
        ("монорепа", "Monorepo"),
        ("монорепе", "Monorepo"),
        ("монорепу", "Monorepo"),
        ("манарепа", "Monorepo"),
        ("станции", "Monorepo"),
        ("yandex station lab", "Monorepo"),
        ("блямба", "Monorepo"),
        ("блямбу", "Monorepo"),
        ("bulb", "Monorepo"),
        ("сайт", "someone.github.io"),
        ("сайте", "someone.github.io"),
        ("рабочем столе", "Desktop"),
        ("десктопе", "Desktop"),
        ("компе", "Desktop"),
        ("компьютере", "Desktop"),
        ("английских заметках", "english-learning-notes"),
    ] {
        let resolved = resolver.resolve(&live, spoken, "", "").expect(spoken);
        assert_eq!(resolved.project, name, "{spoken}");
        assert_eq!(resolved.model, "claude-opus-5-6");
        assert_eq!(resolved.effort, "low");
    }
    for spoken in ["работа", "погода", "станок", "монолит", "кухня"] {
        assert_eq!(
            resolver.resolve(&live, spoken, "", ""),
            Err(ResolveError::TargetNotFound),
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
  - project: proj_example
    aliases: []
"#;
    let error = BbResolver::parse(broken.as_bytes()).expect_err("aliases are required");
    assert!(
        error.contains("no aliases"),
        "expected an alias error, got {error}"
    );
}
