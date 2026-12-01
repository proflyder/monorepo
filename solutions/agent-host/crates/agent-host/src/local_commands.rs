use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::InstanceConfig;

pub const FAILED_TEXT: &str = "Команда не выполнена:";
pub const UNAVAILABLE_TEXT: &str = "сервис недоступен";
const RESERVED: [&str; 10] = [
    "start", "help", "new", "chats", "cancel", "login", "run", "watch", "sync", "compact",
];
const MAX_REPLY_CHARS: usize = 4000;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct LocalCommand {
    pub name: String,
    pub description: String,
    pub server: String,
    pub tool: String,
    #[serde(default)]
    pub arg_tool: Option<String>,
    #[serde(default)]
    pub arg: Option<String>,
}

impl LocalCommand {
    #[must_use]
    pub fn plan(&self, args: &str) -> (String, Value) {
        let args = args.trim();
        match (&self.arg_tool, &self.arg) {
            (Some(tool), Some(arg)) if !args.is_empty() => (tool.clone(), json!({ arg: args })),
            (None, Some(arg)) if !args.is_empty() => (self.tool.clone(), json!({ arg: args })),
            _ => (self.tool.clone(), json!({})),
        }
    }
}

pub fn validate(config: &InstanceConfig) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for command in &config.commands {
        let name = command.name.as_str();
        let valid = !name.is_empty()
            && name.len() <= 32
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !valid {
            return Err(format!(
                "commands.{name}: name must be [a-z0-9_], up to 32 characters"
            ));
        }
        if RESERVED.contains(&name) || !seen.insert(name) {
            return Err(format!("commands.{name}: name is taken"));
        }
        if command.description.trim().is_empty() {
            return Err(format!("commands.{name}: description is required"));
        }
        if command.tool.trim().is_empty() {
            return Err(format!("commands.{name}: tool is required"));
        }
        if command.arg_tool.is_some() && command.arg.is_none() {
            return Err(format!("commands.{name}: arg_tool needs arg"));
        }
        if !config.mcp_servers.contains_key(&command.server) {
            return Err(format!(
                "commands.{name}: unknown mcp server {:?}",
                command.server
            ));
        }
    }
    Ok(())
}

#[must_use]
pub fn find<'a>(config: &'a InstanceConfig, text: &'a str) -> Option<(&'a LocalCommand, &'a str)> {
    let (name, args) = crate::telegram::split_command(text.trim())?;
    config
        .commands
        .iter()
        .find(|command| command.name == name)
        .map(|command| (command, args))
}

#[must_use]
pub fn menu(config: &InstanceConfig) -> Vec<(String, String)> {
    config
        .commands
        .iter()
        .map(|command| (command.name.clone(), command.description.clone()))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalReply {
    Markdown(String),
    Html(String),
}

impl LocalReply {
    #[must_use]
    pub fn plain(&self) -> String {
        match self {
            Self::Markdown(text) => text.clone(),
            Self::Html(html) => crate::markup::html_to_plain(html),
        }
    }
}

#[must_use]
pub fn reply_html(result: &Value) -> Option<String> {
    let html = result["structuredContent"]["details"]["html"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            result["content"].as_array()?.iter().find_map(|part| {
                let value = serde_json::from_str::<Value>(part["text"].as_str()?).ok()?;
                value["details"]["html"].as_str().map(str::to_owned)
            })
        })?;
    let html = html.trim();
    (!html.is_empty() && html.chars().count() <= MAX_REPLY_CHARS).then(|| html.to_owned())
}

#[must_use]
pub fn reply_text(result: &Value) -> Option<String> {
    let structured = &result["structuredContent"];
    let display = structured["details"]["display"]
        .as_str()
        .or_else(|| structured["speech"].as_str())
        .map(str::to_owned)
        .or_else(|| {
            result["content"].as_array().and_then(|content| {
                content.iter().find_map(|part| {
                    let text = part["text"].as_str()?;
                    serde_json::from_str::<Value>(text)
                        .ok()
                        .and_then(|value| {
                            value["details"]["display"]
                                .as_str()
                                .or_else(|| value["speech"].as_str())
                                .map(str::to_owned)
                        })
                        .or_else(|| Some(text.to_owned()))
                })
            })
        })?;
    let display = display.trim();
    (!display.is_empty()).then(|| display.chars().take(MAX_REPLY_CHARS).collect())
}

pub async fn run(config: &InstanceConfig, text: &str) -> Option<LocalReply> {
    let (command, args) = find(config, text)?;
    let Some(server) = config.mcp_servers.get(&command.server) else {
        return Some(LocalReply::Markdown(format!(
            "{FAILED_TEXT} {UNAVAILABLE_TEXT}"
        )));
    };
    let (tool, arguments) = command.plan(args);
    let reply = match crate::mcp_catalog::call_tool(server, &tool, arguments).await {
        Ok(result) => reply_html(&result).map_or_else(
            || {
                LocalReply::Markdown(
                    reply_text(&result)
                        .unwrap_or_else(|| format!("{FAILED_TEXT} {UNAVAILABLE_TEXT}")),
                )
            },
            LocalReply::Html,
        ),
        Err(error) => {
            eprintln!(
                "{}",
                json!({ "event": "local_command_failed", "command": command.name, "error": error })
            );
            LocalReply::Markdown(format!("{FAILED_TEXT} {UNAVAILABLE_TEXT}"))
        }
    };
    Some(reply)
}
