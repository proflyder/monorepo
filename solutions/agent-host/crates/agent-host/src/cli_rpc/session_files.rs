use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::compaction::{ContextUsage, last_matching_line};

const SESSIONS_DIR: &str = "sessions";
const MODELS_CACHE: &str = "models_cache.json";
const FULL_WINDOW_PERCENT: u64 = 100;
const MAX_DEPTH: usize = 4;

#[must_use]
pub fn find(home_dir: &Path, thread_id: &str) -> Option<PathBuf> {
    let suffix = format!("{thread_id}.jsonl");
    let mut found = Vec::new();
    collect(&home_dir.join(SESSIONS_DIR), &suffix, MAX_DEPTH, &mut found);
    found.into_iter().max_by_key(|path| {
        std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
    })
}

fn collect(dir: &Path, suffix: &str, depth: usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                collect(&path, suffix, depth - 1, found);
            }
        } else if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(suffix))
        {
            found.push(path);
        }
    }
}

#[must_use]
pub fn read(home_dir: &Path, thread_id: &str) -> Option<ContextUsage> {
    let path = find(home_dir, thread_id)?;
    let model = last_matching_line(&path, turn_model);
    let mut usage = last_matching_line(&path, token_count)?;
    usage.model = model.or(usage.model);
    Some(usage)
}

fn turn_model(line: &Value) -> Option<String> {
    (line["type"] == "turn_context")
        .then(|| line["payload"]["model"].as_str().map(str::to_owned))
        .flatten()
}

fn token_count(line: &Value) -> Option<ContextUsage> {
    let payload = &line["payload"];
    if line["type"] != "event_msg" || payload["type"] != "token_count" {
        return None;
    }
    let info = &payload["info"];
    let counters = if info["last_token_usage"].is_object() {
        &info["last_token_usage"]
    } else {
        &info["total_token_usage"]
    };
    Some(ContextUsage {
        tokens: counters["input_tokens"].as_u64()?,
        window: info["model_context_window"].as_u64(),
        model: None,
    })
}

#[must_use]
pub fn catalog_window(home_dir: &Path, model: &str) -> Option<u64> {
    let raw = std::fs::read_to_string(home_dir.join(MODELS_CACHE)).ok()?;
    let cache: Value = serde_json::from_str(&raw).ok()?;
    let entry = cache["models"]
        .as_array()?
        .iter()
        .find(|entry| entry["slug"].as_str() == Some(model))?;
    let window = entry["context_window"]
        .as_u64()
        .filter(|window| *window > 0)?;
    let percent = entry["effective_context_window_percent"]
        .as_u64()
        .filter(|percent| (1..=FULL_WINDOW_PERCENT).contains(percent))
        .unwrap_or(FULL_WINDOW_PERCENT);
    Some(window * percent / FULL_WINDOW_PERCENT)
}
