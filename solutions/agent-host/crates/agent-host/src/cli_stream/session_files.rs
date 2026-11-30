use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::compaction::{ContextUsage, last_matching_line};

const PROJECTS_DIR: &str = "projects";

#[must_use]
pub fn find(config_dir: &Path, native_id: &str) -> Option<PathBuf> {
    let file_name = format!("{native_id}.jsonl");
    std::fs::read_dir(config_dir.join(PROJECTS_DIR))
        .ok()?
        .filter_map(Result::ok)
        .map(|project| project.path().join(&file_name))
        .find(|candidate| candidate.is_file())
}

#[must_use]
pub fn read(config_dir: &Path, native_id: &str) -> Option<ContextUsage> {
    last_matching_line(&find(config_dir, native_id)?, assistant_usage)
}

fn assistant_usage(line: &Value) -> Option<ContextUsage> {
    if line["type"] != "assistant" || line["isSidechain"] == true {
        return None;
    }
    let message = &line["message"];
    let usage = message["usage"].as_object()?;
    let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let tokens = count("input_tokens")
        + count("cache_read_input_tokens")
        + count("cache_creation_input_tokens");
    if tokens == 0 {
        return None;
    }
    Some(ContextUsage {
        tokens,
        window: None,
        model: message["model"].as_str().map(str::to_owned),
    })
}
