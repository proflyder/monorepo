use std::path::Path;

use axum::extract::State;
use serde_json::{Value, json};

use super::Shared;
use crate::config::InstanceConfig;

pub struct SkillInfo {
    pub name: String,
    pub description: String,
    pub category: Option<String>,
}

fn split_front_matter(text: &str) -> (&str, &str) {
    text.strip_prefix(
        "---
",
    )
    .and_then(|rest| {
        rest.find(
            "
---",
        )
        .map(|end| (&rest[..end], rest[end + 4..].trim_start_matches('-')))
    })
    .unwrap_or(("", text))
}

#[must_use]
pub fn read_skill(dir: &Path, name: &str) -> SkillInfo {
    let text = std::fs::read_to_string(dir.join(name).join("SKILL.md")).unwrap_or_default();
    let (front, body) = split_front_matter(&text);
    let field = |name: &str| {
        front
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.trim() == name)
            .map(|(_, value)| value.trim().trim_matches('"').to_owned())
    };
    let description = field("description");
    let category = field("category");
    let description = description.unwrap_or_else(|| {
        body.lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with('#'))
            .unwrap_or_default()
            .to_owned()
    });
    SkillInfo {
        name: name.to_owned(),
        description,
        category,
    }
}

#[must_use]
pub fn skills_payload(config: &InstanceConfig) -> Value {
    let data: Vec<Value> = config
        .skills
        .enabled
        .iter()
        .map(|name| {
            let skill = config.skills.dir.as_deref().map_or_else(
                || SkillInfo {
                    name: name.clone(),
                    description: String::new(),
                    category: None,
                },
                |dir| read_skill(dir, name),
            );
            let mut entry = json!({ "name": skill.name, "description": skill.description });
            if let Some(category) = skill.category {
                entry["category"] = Value::String(category);
            }
            entry
        })
        .collect();
    json!({ "object": "list", "data": data })
}

#[must_use]
pub fn toolsets_payload(config: &InstanceConfig, channel: &str) -> Value {
    let selected = config.channels.get(channel);
    let channel_toolsets = selected
        .map(|channel| channel.toolsets.clone())
        .unwrap_or_default();
    let channel_servers = selected
        .and_then(|channel| channel.mcp_servers.clone())
        .unwrap_or_else(|| config.mcp_servers.keys().cloned().collect());
    let mut data: Vec<Value> = config
        .toolsets
        .iter()
        .map(|(name, patterns)| {
            json!({
                "name": name,
                "label": name,
                "description": "",
                "enabled": channel_toolsets.contains(name),
                "configured": true,
                "tools": patterns,
            })
        })
        .collect();
    data.extend(config.mcp_servers.iter().map(|(name, server)| {
        json!({
            "name": format!("mcp-{name}"),
            "label": name,
            "description": server.description.clone().unwrap_or_default(),
            "enabled": channel_servers.contains(name),
            "configured": true,
            "tools": [],
        })
    }));
    json!({ "object": "list", "platform": "api_server", "data": data })
}

pub async fn skills(State(state): State<Shared>) -> axum::Json<Value> {
    axum::Json(skills_payload(&state.host.config))
}

pub async fn toolsets(State(state): State<Shared>) -> axum::Json<Value> {
    axum::Json(toolsets_payload(
        &state.host.config,
        &state.api.sessions_channel,
    ))
}
