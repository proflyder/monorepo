use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Migrated {
    pub url: String,
    pub token: String,
    pub place: String,
}

impl Migrated {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.url.is_empty() && self.token.is_empty() && self.place.is_empty()
    }
}

fn text(v: Option<&Value>) -> String {
    let v = match v {
        Some(Value::Object(o)) => o.get("value"),
        other => other,
    };
    match v {
        Some(Value::String(s)) => s.trim().to_owned(),
        _ => String::new(),
    }
}

fn score(path: &str, obj: &serde_json::Map<String, Value>) -> Option<(u8, Migrated)> {
    if !obj.contains_key("serverurl") && !obj.contains_key("token") {
        return None;
    }
    let found = Migrated {
        url: text(obj.get("serverurl")),
        token: text(obj.get("token")),
        place: text(obj.get("weatherplace")),
    };
    if found.is_empty() {
        return None;
    }
    let bulb = u8::from(path.to_ascii_lowercase().contains("bulb"));
    Some((bulb, found))
}

fn walk(path: &str, v: &Value, best: &mut Option<(u8, Migrated)>) {
    let Value::Object(obj) = v else {
        return;
    };
    if let Some(candidate) = score(path, obj)
        && best.as_ref().is_none_or(|b| candidate.0 > b.0)
    {
        *best = Some(candidate);
    }
    for (key, child) in obj {
        walk(&format!("{path}/{key}"), child, best);
    }
}

#[must_use]
pub fn extract(config: &Value) -> Option<Migrated> {
    let mut best = None;
    walk("", config, &mut best);
    best.map(|(_, m)| m)
}

#[must_use]
pub fn library_paths(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(|line| {
            let mut parts = line.split('"').filter(|p| !p.trim().is_empty());
            (parts.next()? == "path").then(|| parts.next())?
        })
        .map(|p| PathBuf::from(p.replace("\\\\", "\\")))
        .collect()
}

#[must_use]
pub fn candidates(steam_roots: &[PathBuf], vdf: Option<&str>) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = steam_roots.to_vec();
    if let Some(vdf) = vdf {
        roots.extend(library_paths(vdf));
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for root in roots {
        let p = root
            .join("steamapps")
            .join("common")
            .join("wallpaper_engine")
            .join("config.json");
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

#[must_use]
pub fn render_toml(m: &Migrated, token_file: Option<&Path>) -> String {
    use std::fmt::Write;
    let q = |s: &str| Value::String(s.to_owned()).to_string();
    let mut out = String::from("[server]\n");
    if !m.url.is_empty() {
        writeln!(out, "url = {}", q(&m.url)).ok();
    }
    if let Some(f) = token_file {
        writeln!(out, "token_file = {}", q(&f.to_string_lossy())).ok();
    }
    if !m.place.is_empty() {
        write!(out, "\n[weather]\nplace = {}\n", q(&m.place)).ok();
    }
    out
}

#[cfg(windows)]
#[must_use]
pub fn find_wallpaper_engine() -> Option<Migrated> {
    let mut roots = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(base) = std::env::var_os(var) {
            roots.push(PathBuf::from(base).join("Steam"));
        }
    }
    for drive in 'C'..='H' {
        roots.push(PathBuf::from(format!("{drive}:\\SteamLibrary")));
    }
    let vdf = roots
        .iter()
        .find_map(|r| std::fs::read_to_string(r.join("steamapps").join("libraryfolders.vdf")).ok());
    candidates(&roots, vdf.as_deref())
        .into_iter()
        .filter_map(|p| std::fs::read(p).ok())
        .filter_map(|b| serde_json::from_slice::<Value>(&b).ok())
        .find_map(|v| extract(&v))
}

#[cfg(not(windows))]
#[must_use]
pub fn find_wallpaper_engine() -> Option<Migrated> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extracts_bulb_properties_over_other_wallpapers() {
        let config = json!({
            "user": {
                "general": {"wallpaperconfig": {}},
                "wproperties": {
                    "C:/other/project.json": {"serverurl": "https://other.example", "token": "x"},
                    "C:/Wallpapers/Bulb/project.json": {
                        "serverurl": {"value": " https://control.home.example "},
                        "token": "secret",
                        "weatherplace": "Testgrad",
                        "hud": true
                    }
                }
            }
        });
        assert_eq!(
            extract(&config),
            Some(Migrated {
                url: "https://control.home.example".into(),
                token: "secret".into(),
                place: "Testgrad".into(),
            })
        );
    }

    #[test]
    fn nothing_to_migrate() {
        assert_eq!(extract(&json!({"user": {"general": {}}})), None);
        assert_eq!(extract(&json!({"a": {"serverurl": "", "token": ""}})), None);
        assert_eq!(extract(&json!([1, 2])), None);
    }

    #[test]
    fn steam_library_folders() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t\t\"label\"\t\t\"\"\n\t}\n}\n";
        let paths = library_paths(vdf);
        assert_eq!(
            paths,
            vec![
                PathBuf::from("C:\\Program Files (x86)\\Steam"),
                PathBuf::from("D:\\SteamLibrary")
            ]
        );
        let all = candidates(
            &[PathBuf::from("C:\\Program Files (x86)\\Steam")],
            Some(vdf),
        );
        assert_eq!(all.len(), 2);
        assert!(all[1].ends_with("config.json"));
    }

    #[test]
    fn toml_is_parseable_by_the_config() {
        let m = Migrated {
            url: "https://control.home.example".into(),
            token: "t".into(),
            place: "Test \"grad\"".into(),
        };
        let text = render_toml(&m, Some(Path::new("C:\\Users\\u\\hud.token")));
        let parsed = crate::config::Config::parse(&text).unwrap();
        assert_eq!(parsed.server.url, "https://control.home.example");
        assert_eq!(parsed.weather.place, "Test \"grad\"");
        assert_eq!(
            parsed.server.token_file.unwrap(),
            PathBuf::from("C:\\Users\\u\\hud.token")
        );
    }
}
