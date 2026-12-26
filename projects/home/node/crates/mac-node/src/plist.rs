use serde_json::Value;

const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
"#;

#[must_use]
pub fn plist(value: &Value) -> String {
    let mut lines = Vec::new();
    write(&mut lines, value, 0);
    format!("{HEAD}{}\n</plist>\n", lines.join("\n"))
}

fn write(lines: &mut Vec<String>, value: &Value, depth: usize) {
    let pad = "  ".repeat(depth);
    match value {
        Value::Null => {}
        Value::Bool(value) => lines.push(format!("{pad}<{value}/>")),
        Value::Number(value) => lines.push(format!("{pad}<integer>{value}</integer>")),
        Value::String(value) => lines.push(format!("{pad}<string>{}</string>", safe(value))),
        Value::Array(values) => {
            lines.push(format!("{pad}<array>"));
            for value in values {
                write(lines, value, depth + 1);
            }
            lines.push(format!("{pad}</array>"));
        }
        Value::Object(values) => {
            lines.push(format!("{pad}<dict>"));
            for (key, value) in values {
                lines.push(format!("{pad}  <key>{}</key>", safe(key)));
                write(lines, value, depth + 1);
            }
            lines.push(format!("{pad}</dict>"));
        }
    }
}

fn safe(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use node_release::system::System;
    use serde_json::json;

    use super::*;
    use crate::host::Mac;

    #[test]
    fn the_system_reads_back_what_was_written() {
        let value = json!({
            "Label": "a & <b>",
            "KeepAlive": {"SuccessfulExit": false},
            "Times": [{"Hour": 4}, {"Hour": 16}],
            "Enabled": true,
        });
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("test.plist");
        std::fs::write(&path, plist(&value)).expect("write");
        let path = path.to_str().expect("text");
        let json = Mac
            .run("/usr/bin/plutil", &["-convert", "json", "-o", "-", path])
            .expect("plutil");
        assert_eq!(serde_json::from_str::<Value>(&json).expect("json"), value);
    }
}
