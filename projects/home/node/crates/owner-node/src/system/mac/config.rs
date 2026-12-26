use std::path::{Component, Path};

pub const SEPARATOR_RULE: &str = "`:`";

#[must_use]
pub fn is_account(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '_', '.'])
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

#[must_use]
pub fn is_plain(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|part| matches!(part, Component::RootDir | Component::Normal(_)))
        && path
            .to_str()
            .is_some_and(|text| !text.contains(':') && !text.contains(char::is_control))
}

#[cfg(test)]
pub mod tests {
    use serde_json::{Value, json};

    pub const EXAMPLE: &[u8] = include_bytes!("../../../../../mac-node.example.json");

    pub const REFUSED: [fn(&mut Value); 5] = [
        |value| value["owner"]["name"] = "_agentnode".into(),
        |value| value["owner"]["name"] = "a b".into(),
        |value| value["owner"]["home"] = "Users/owner".into(),
        |value| value["path"] = json!(["/opt/a:/tmp"]),
        |value| value["path"] = json!(["/opt/../tmp"]),
    ];
}
