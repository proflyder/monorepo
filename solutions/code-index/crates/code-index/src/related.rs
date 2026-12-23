use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use code_index_core::{Definition, Kind, Language, Page, Result};

use crate::answer::{Answer, DefinitionLine, Places, Use, cut};
use crate::pages::Pages;
use crate::render::clean;
use crate::search;

const MIN_NAME: usize = 4;
const MAX_DEFINITIONS: usize = 22;
const MAX_CHECKED: usize = 48;
const MAX_NAMESAKES: usize = 4;
const MAX_USED_NAMES: usize = 14;
const MAX_FILES_READ: usize = 60;
const SHOWN_FILES: usize = 4;
const SHOWN_LINES: usize = 4;
const LINE: usize = 110;
const NEAR: usize = 2;
const TITLES: usize = 48;
const COMMON: &[&str] = &[
    "new",
    "default",
    "from",
    "into",
    "get",
    "set",
    "run",
    "main",
    "name",
    "value",
    "state",
    "config",
    "error",
    "result",
    "build",
    "start",
    "stop",
    "open",
    "close",
    "read",
    "write",
    "send",
    "next",
    "key",
    "data",
    "item",
    "items",
    "list",
    "id",
    "text",
    "map",
    "with",
    "apply",
    "create",
    "update",
    "invoke",
    "companion",
    "Error",
    "Result",
    "Config",
    "State",
    "Factory",
    "load",
    "save",
    "add",
    "remove",
    "find",
    "push",
    "check",
    "Kind",
    "Options",
    "Some",
    "None",
    "String",
    "self",
    "Self",
    "true",
    "false",
    "null",
    "this",
    "test",
    "tests",
];

#[derive(Debug, Clone)]
pub struct Shown {
    pub path: String,
    pub lines: Range<usize>,
    pub name: Option<String>,
    pub weight: f32,
}

#[derive(Default)]
struct Wanted {
    weight: f32,
    sources: BTreeSet<String>,
    is_called: bool,
    is_bound: bool,
}

struct Chosen {
    name: String,
    wanted: Wanted,
    files: Vec<(String, bool)>,
}

struct Import {
    names: HashSet<String>,
}

pub fn is_noise(path: &str) -> bool {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    path.contains("generated")
        || name.ends_with(".lock")
        || name.contains("-lock.")
        || name.contains(".lock.")
        || name.contains(".min.")
}

fn is_plain_code(path: &str) -> bool {
    let is_data = [".json", ".svg", ".csv"]
        .iter()
        .any(|extension| path.ends_with(extension));
    search::kind_of(path) == search::Kind::Code && !is_noise(path) && !is_data
}

pub fn add(
    pages: &mut Pages<'_>,
    shown: &[Shown],
    budget: usize,
    answer: &mut Answer,
) -> Result<()> {
    let budget = budget.saturating_sub(TITLES);
    let left = budget - add_definitions(pages, shown, budget * 3 / 5, answer)?;
    add_uses(pages, shown, left, answer)
}

fn add_definitions(
    pages: &mut Pages<'_>,
    shown: &[Shown],
    budget: usize,
    answer: &mut Answer,
) -> Result<usize> {
    let mut imports = HashMap::new();
    let mut wanted: BTreeMap<String, Wanted> = BTreeMap::new();
    for part in shown {
        let Some(page) = pages.get(&part.path)? else {
            continue;
        };
        if !imports.contains_key(&part.path) {
            imports.insert(part.path.clone(), read_imports(&page));
        }
        collect(&page, part, &mut wanted);
    }
    for part in shown {
        let Some(page) = pages.get(&part.path)? else {
            continue;
        };
        for found in &page.definitions {
            if part.lines.contains(&found.line) {
                wanted.remove(&found.name);
            }
        }
    }
    let mut ordered: Vec<(String, Wanted)> = wanted.into_iter().collect();
    ordered.sort_by(|(_, a), (_, b)| b.weight.total_cmp(&a.weight));

    let mut chosen: Vec<Chosen> = Vec::new();
    for (name, wanted) in ordered {
        if chosen.len() == MAX_CHECKED {
            break;
        }
        let files = nearest(pages.symbols.defining(&name)?, &name, &wanted, &imports);
        if !files.is_empty() {
            chosen.push(Chosen {
                name,
                wanted,
                files,
            });
        }
    }
    let paths: Vec<&str> = chosen
        .iter()
        .flat_map(|chosen| chosen.files.iter().map(|(path, _)| path.as_str()))
        .collect();
    pages.load(&paths)?;
    let mut used = 0;
    for Chosen {
        name,
        wanted,
        files,
    } in &chosen
    {
        if answer.definitions.len() == MAX_DEFINITIONS {
            break;
        }
        let Some(line) = definition_line(pages, name, wanted, files)? else {
            continue;
        };
        let size = line.print().len();
        if used + size > budget {
            break;
        }
        if !answer.definitions.contains(&line) {
            used += size;
            answer.definitions.push(line);
        }
    }
    Ok(used)
}

fn collect(page: &Page, part: &Shown, wanted: &mut BTreeMap<String, Wanted>) {
    let code = page.code(part.lines.clone());
    let mut seen: HashMap<&str, (bool, bool)> = HashMap::new();
    for (name, before, after) in identifiers(code) {
        if name.len() < MIN_NAME || COMMON.contains(&name) || part.name.as_deref() == Some(name) {
            continue;
        }
        let is_called = after.starts_with(b"(")
            || after.starts_with(b"!(")
            || after.starts_with(b"::<")
            || after.starts_with(b" {") && page.language == Language::Kotlin;
        let is_bound = after.starts_with(b":") && !after.starts_with(b"::")
            || [b"let ".as_slice(), b"mut ", b"val ", b"var ", b"const "]
                .iter()
                .any(|start| before.ends_with(start));
        let known = seen.entry(name).or_default();
        *known = (known.0 | is_called, known.1 | is_bound);
    }
    for (name, (is_called, is_bound)) in seen {
        let is_loud = !name.bytes().any(|byte| byte.is_ascii_lowercase());
        let wanted = wanted.entry(name.to_owned()).or_default();
        wanted.weight += part.weight * if is_loud { 2.0 } else { 1.0 };
        wanted.sources.insert(part.path.clone());
        wanted.is_called |= is_called;
        wanted.is_bound |= is_bound;
    }
}

fn identifiers(code: &[u8]) -> impl Iterator<Item = (&str, &[u8], &[u8])> {
    let is_word = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at + code[at..].iter().position(is_word)?;
        let length = code[start..].iter().position(|byte| !is_word(byte));
        let end = length.map_or(code.len(), |length| start + length);
        at = end;
        let name = std::str::from_utf8(&code[start..end]).unwrap_or_default();
        Some((name, &code[..start], &code[end..]))
    })
}

fn read_imports(page: &Page) -> Vec<Import> {
    let statements = page.imports.iter().map(|lines| page.text(lines.clone()));
    statements
        .map(|text| Import {
            names: identifiers(text)
                .map(|(name, _, _)| name.to_owned())
                .collect(),
        })
        .collect()
}

fn nearest(
    files: Vec<&str>,
    name: &str,
    wanted: &Wanted,
    imports: &HashMap<String, Vec<Import>>,
) -> Vec<(String, bool)> {
    let is_compound = is_compound(name);
    let mut found: Vec<(usize, usize, String)> = Vec::new();
    for path in files {
        let best = wanted
            .sources
            .iter()
            .filter(|source| Language::of(source, b"") == Language::of(path, b""))
            .filter_map(|source| {
                let near = shared_dirs(source, path);
                let imported = imports[source]
                    .iter()
                    .filter(|import| import.names.contains(name))
                    .map(|import| 1 + matching_parts(import, path))
                    .max()
                    .unwrap_or(0);
                let is_same_dir = dir(source) == dir(path);
                let is_type = name.starts_with(|first: char| first.is_ascii_uppercase());
                let is_likely = source == path
                    || imported > 1
                    || is_same_dir && (is_compound || is_type)
                    || is_compound && near >= NEAR;
                is_likely.then_some((imported, near + usize::from(is_same_dir)))
            })
            .max();
        if let Some((imported, near)) = best
            && is_plain_code(path)
        {
            found.push((imported, near, path.to_owned()));
        }
    }
    found.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)).then_with(|| a.2.cmp(&b.2)));
    let is_imported = found.first().is_some_and(|(imported, _, _)| *imported > 0);
    if !is_imported && found.len() > MAX_NAMESAKES {
        return Vec::new();
    }
    found.truncate(2);
    found
        .into_iter()
        .map(|(imported, _, path)| (path, imported > 0))
        .collect()
}

fn definition_line(
    pages: &mut Pages<'_>,
    name: &str,
    wanted: &Wanted,
    files: &[(String, bool)],
) -> Result<Option<DefinitionLine>> {
    for (path, is_imported) in files {
        let Some(page) = pages.get(path)? else {
            continue;
        };
        let is_same_file = wanted.sources.contains(path);
        let is_member = |found: &Definition| {
            found.kind == Kind::Value && found.parent.is_some() && !is_same_file
        };
        let found = page.definitions.iter().find(|found| {
            found.name == name
                && !found.is_local
                && !found.is_test
                && !is_member(found)
                && is_really_used(found, wanted, *is_imported || is_same_file)
        });
        if let Some(found) = found {
            return Ok(Some(line_of(path, &page, found)));
        }
    }
    Ok(None)
}

fn is_really_used(found: &Definition, wanted: &Wanted, is_sure: bool) -> bool {
    match found.kind {
        Kind::Type => true,
        Kind::Function => (is_sure || wanted.is_called) && !wanted.is_bound,
        Kind::Value => {
            let first = found.name.as_bytes().first();
            !wanted.is_bound && is_sure || first.is_some_and(u8::is_ascii_uppercase)
        }
        Kind::Scope | Kind::Section => false,
    }
}

pub fn line_of(path: &str, page: &Arc<Page>, found: &Definition) -> DefinitionLine {
    DefinitionLine {
        path: clean(path),
        from: found.line + 1,
        to: found.lines.end,
        text: cut(page.line(found.line).trim_ascii(), LINE),
    }
}

fn is_compound(name: &str) -> bool {
    let inner = name.trim_matches('_');
    inner.contains('_')
        || inner
            .chars()
            .zip(inner.chars().skip(1))
            .any(|(a, b)| a.is_ascii_lowercase() && b.is_ascii_uppercase())
}

fn dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn shared_dirs(a: &str, b: &str) -> usize {
    let pairs = dir(a).split('/').zip(dir(b).split('/'));
    pairs.take_while(|(a, b)| a == b && !a.is_empty()).count()
}

fn matching_parts(import: &Import, path: &str) -> usize {
    let whole = path.split(['/', '.']).map(|part| part.replace('-', "_"));
    let pieces = path.split(['/', '.', '-']).map(str::to_owned);
    whole
        .chain(pieces)
        .collect::<HashSet<_>>()
        .iter()
        .filter(|part| import.names.contains(*part))
        .count()
}

fn add_uses(pages: &Pages<'_>, shown: &[Shown], budget: usize, answer: &mut Answer) -> Result<()> {
    let mut names: Vec<(&str, &str)> = Vec::new();
    for part in shown {
        let Some(name) = part.name.as_deref() else {
            continue;
        };
        let is_known = names.iter().any(|(known, _)| *known == name);
        if name.len() > MIN_NAME
            && !is_known
            && !COMMON.contains(&name)
            && names.len() < MAX_USED_NAMES
            && matches!(pages.symbols.defining(name)?.len(), 1 | 2)
        {
            names.push((name, &part.path));
        }
    }
    let wanted: Vec<&str> = names.iter().map(|(name, _)| *name).collect();
    let mentions = pages.symbols.mentions(
        &wanted,
        MAX_FILES_READ,
        |index, path| {
            let (name, home) = names[index];
            is_plain_code(path)
                && (is_compound(name)
                    || !name.bytes().any(|byte| byte.is_ascii_lowercase())
                    || Language::of(path, b"") == Language::of(home, b"")
                        && shared_dirs(home, path) >= NEAR)
        },
        |index, path| usize::MAX - shared_dirs(names[index].1, path),
    )?;
    let mut used = 0;
    for (name, mentions) in wanted.iter().zip(mentions) {
        let definitions = pages.symbols.defining(name)?;
        let mut places: Vec<Places> = Vec::new();
        for (path, mut lines) in mentions.files {
            lines.retain(|line| {
                !shown
                    .iter()
                    .any(|part| part.path == path && part.lines.contains(line))
            });
            if definitions.contains(&path.as_str()) {
                lines.retain(|line| !is_definition(pages, &path, name, *line));
            }
            if !lines.is_empty() {
                lines.truncate(SHOWN_LINES);
                places.push(Places {
                    path: clean(&path),
                    lines: lines.iter().map(|line| line + 1).collect(),
                });
            }
        }
        if places.is_empty() {
            continue;
        }
        let more_files = places.len().saturating_sub(SHOWN_FILES);
        places.truncate(SHOWN_FILES);
        let found = Use {
            name: (*name).to_owned(),
            places,
            more_files,
        };
        used += found.print().len();
        if used > budget {
            break;
        }
        answer.uses.push(found);
    }
    Ok(())
}

fn is_definition(pages: &Pages<'_>, path: &str, name: &str, line: usize) -> bool {
    pages.cached(path).is_some_and(|page| {
        page.definitions
            .iter()
            .any(|found| found.line == line && found.name == name)
    })
}
