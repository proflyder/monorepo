use serde::de::DeserializeOwned;
use serde_json::Value;

pub const STRICT_SECTIONS: [&str; 6] = [
    "runner",
    "channels",
    "mcp_servers",
    "toolsets",
    "egress",
    "agents",
];
const MAX_IGNORED: usize = 64;

#[derive(Debug)]
pub struct Parsed<T> {
    pub value: T,
    pub ignored: Vec<String>,
}

pub fn parse<T: DeserializeOwned>(tree: Value) -> Result<Parsed<T>, String> {
    parse_where(tree, |parent| !is_strict(parent))
}

pub fn parse_where<T: DeserializeOwned>(
    mut tree: Value,
    tolerates: impl Fn(&[String]) -> bool,
) -> Result<Parsed<T>, String> {
    let mut ignored = Vec::new();
    loop {
        let error = match serde_path_to_error::deserialize::<_, T>(&tree) {
            Ok(value) => return Ok(Parsed { value, ignored }),
            Err(error) => error,
        };
        let message = error.inner().to_string();
        let Some(field) = unknown_field(&message) else {
            return Err(format!("{}: {message}", error.path()));
        };
        let mut parent = segments(&error.path().to_string());
        if parent.last() == Some(&field) {
            parent.pop();
        }
        let path = dotted(&parent, &field);
        if !tolerates(&parent)
            || ignored.len() >= MAX_IGNORED
            || !remove(&mut tree, &parent, &field)
        {
            return Err(format!("{path}: {message}"));
        }
        ignored.push(path);
    }
}

#[must_use]
pub fn unknown_field(message: &str) -> Option<String> {
    let rest = message.strip_prefix("unknown field `")?;
    rest.split('`').next().map(str::to_owned)
}

fn segments(path: &str) -> Vec<String> {
    path.split('.')
        .filter(|segment| !segment.is_empty() && *segment != "?")
        .map(|segment| segment.trim_end_matches(']').replace('[', "."))
        .flat_map(|segment| segment.split('.').map(str::to_owned).collect::<Vec<_>>())
        .collect()
}

fn dotted(parent: &[String], field: &str) -> String {
    parent
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(field))
        .collect::<Vec<_>>()
        .join(".")
}

#[must_use]
pub fn is_strict(parent: &[String]) -> bool {
    parent
        .first()
        .is_some_and(|section| STRICT_SECTIONS.contains(&section.as_str()))
}

fn remove(tree: &mut Value, parent: &[String], field: &str) -> bool {
    let target = parent.iter().try_fold(tree, |node, segment| match node {
        Value::Object(map) => map.get_mut(segment),
        Value::Array(items) => segment
            .parse::<usize>()
            .ok()
            .and_then(|index| items.get_mut(index)),
        _ => None,
    });
    target
        .and_then(Value::as_object_mut)
        .and_then(|map| map.remove(field))
        .is_some()
}
