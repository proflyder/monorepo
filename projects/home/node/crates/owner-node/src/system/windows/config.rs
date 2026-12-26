use std::path::{Component, Path, Prefix};

pub const SEPARATOR_RULE: &str = "`;`, on a drive";

const NOT_IN_NAMES: &[char] = &[
    '"', '/', '\\', '[', ']', ':', ';', '|', '=', ',', '+', '*', '?', '<', '>', '@',
];

#[must_use]
pub fn is_account(name: &str) -> bool {
    !name.is_empty() && !name.contains(NOT_IN_NAMES) && !name.contains(char::is_control)
}

#[must_use]
pub fn is_plain(path: &Path) -> bool {
    let mut parts = path.components();
    let on_a_drive = matches!(
        parts.next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_))
    );
    on_a_drive
        && parts.next() == Some(Component::RootDir)
        && parts.all(|part| matches!(part, Component::Normal(_)))
        && path
            .to_str()
            .is_some_and(|text| !text.contains([';', '"']) && !text.contains(char::is_control))
}

#[cfg(test)]
pub mod tests {
    use serde_json::{Value, json};

    pub const EXAMPLE: &[u8] = include_bytes!("../../../../../windows-node.example.json");

    pub const REFUSED: [fn(&mut Value); 6] = [
        |value| value["owner"]["name"] = r"PC\owner".into(),
        |value| value["owner"]["home"] = r"Users\owner".into(),
        |value| value["owner"]["home"] = r"\\server\owner".into(),
        |value| value["owner"]["home"] = r"C:owner".into(),
        |value| value["path"] = json!([r"C:\a;C:\b"]),
        |value| value["path"] = json!([r"C:\a\..\b"]),
    ];
}
