use super::syntax::{Language, is_word};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Function,
    Type,
    Scope,
    Value,
    Section,
}

impl Kind {
    pub(crate) const fn has_members(self) -> bool {
        matches!(self, Self::Type | Self::Scope)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found<'a> {
    pub(crate) kind: Kind,
    pub(crate) name: &'a [u8],
}

const RUST_MODIFIERS: &[&[u8]] = &[b"pub", b"async", b"unsafe", b"extern", b"default"];
const KOTLIN_MODIFIERS: &[&[u8]] = &[
    b"public",
    b"private",
    b"internal",
    b"protected",
    b"override",
    b"suspend",
    b"data",
    b"sealed",
    b"abstract",
    b"open",
    b"final",
    b"inline",
    b"value",
    b"operator",
    b"infix",
    b"tailrec",
    b"external",
    b"lateinit",
    b"const",
    b"inner",
    b"annotation",
    b"expect",
    b"actual",
    b"enum",
];
const SCRIPT_MODIFIERS: &[&[u8]] = &[
    b"export",
    b"default",
    b"async",
    b"declare",
    b"abstract",
    b"public",
    b"private",
    b"protected",
    b"static",
    b"readonly",
    b"override",
    b"get",
    b"set",
];
const CONTROL: &[&[u8]] = &[
    b"if",
    b"for",
    b"while",
    b"switch",
    b"catch",
    b"return",
    b"else",
    b"do",
    b"with",
    b"function",
    b"sizeof",
    b"defined",
    b"new",
    b"await",
    b"throw",
    b"super",
];

struct Cursor<'a> {
    line: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn skip_space(&mut self) {
        self.line = self.line.trim_ascii_start();
    }

    fn word(&mut self) -> &'a [u8] {
        self.skip_space();
        let end = self
            .line
            .iter()
            .position(|byte| !is_word(*byte) && *byte != b'$');
        let (word, rest) = self.line.split_at(end.unwrap_or(self.line.len()));
        self.line = rest;
        word
    }

    fn eat(&mut self, start: &[u8]) -> bool {
        let rest = self.line.strip_prefix(start);
        self.line = rest.unwrap_or(self.line);
        rest.is_some()
    }

    fn group(&mut self, open: u8, close: u8) {
        self.skip_space();
        if self.line.first() != Some(&open) {
            return;
        }
        let mut depth = 0;
        for (at, byte) in self.line.iter().enumerate() {
            if *byte == open {
                depth += 1;
            } else if *byte == close && (close != b'>' || self.line[at - 1] != b'-') {
                depth -= 1;
                if depth == 0 {
                    self.line = &self.line[at + 1..];
                    return;
                }
            }
        }
        self.line = &[];
    }

    fn attributes(&mut self) {
        loop {
            self.skip_space();
            if self.line.starts_with(b"#[") {
                self.line = &self.line[1..];
                self.group(b'[', b']');
            } else if self.eat(b"@") {
                while !self.word().is_empty() && (self.eat(b".") || self.eat(b":")) {}
                if self.line.first() == Some(&b'(') {
                    self.group(b'(', b')');
                }
            } else {
                return;
            }
        }
    }

    fn quoted(&mut self) -> Option<&'a [u8]> {
        self.skip_space();
        let rest = self.line.strip_prefix(b"`")?;
        let end = rest.iter().position(|byte| *byte == b'`')?;
        self.line = &rest[end + 1..];
        Some(&rest[..end])
    }
}

pub fn indent(line: &[u8]) -> usize {
    line.iter()
        .position(|byte| !matches!(byte, b' ' | b'\t'))
        .unwrap_or(line.len())
}

pub fn definition(line: &[u8], language: Language, container: Option<Kind>) -> Option<Found<'_>> {
    let depth = indent(line);
    let line = line[depth..].trim_ascii_end();
    let first = *line.first()?;
    if !is_word(first) && !matches!(first, b'@' | b'#' | b'*') || first.is_ascii_digit() {
        return None;
    }
    let is_member = container.map_or(depth == 0, Kind::has_members);
    let cursor = Cursor { line };
    let found = match language {
        Language::Rust => rust(cursor),
        Language::Kotlin => kotlin(cursor),
        Language::Script => script(cursor, container),
        Language::Python => python(cursor),
        Language::Shell => shell(cursor),
        Language::C => c(cursor, depth),
        Language::Proto => proto(cursor),
        Language::Yaml | Language::Toml | Language::Other => None,
    }?;
    let starts_well = found
        .name
        .first()
        .is_some_and(|first| !first.is_ascii_digit());
    (starts_well && (is_member || found.kind != Kind::Value)).then_some(found)
}

const fn found(kind: Kind, name: &[u8]) -> Option<Found<'_>> {
    Some(Found { kind, name })
}

fn rust(mut cursor: Cursor<'_>) -> Option<Found<'_>> {
    cursor.attributes();
    let mut word = cursor.word();
    loop {
        if word == b"const" {
            let rest = cursor.line.trim_ascii_start();
            if ![b"fn ".as_slice(), b"unsafe ", b"async ", b"extern "]
                .iter()
                .any(|start| rest.starts_with(start))
            {
                break;
            }
        } else if !RUST_MODIFIERS.contains(&word) {
            break;
        }
        cursor.group(b'(', b')');
        cursor.group(b'"', b'"');
        if cursor.line.starts_with(b" \"") || cursor.line.starts_with(b"\"") {
            let rest = cursor.line.trim_ascii_start();
            let end = rest.iter().skip(1).position(|byte| *byte == b'"')?;
            cursor.line = &rest[end + 2..];
        }
        word = cursor.word();
    }
    let kind = match word {
        b"fn" => Kind::Function,
        b"struct" | b"enum" | b"trait" | b"union" => Kind::Type,
        b"type" | b"const" => Kind::Value,
        b"static" => {
            cursor.skip_space();
            cursor.eat(b"mut ");
            Kind::Value
        }
        b"mod" => {
            let name = cursor.word();
            cursor.skip_space();
            return cursor.eat(b"{").then_some(Found {
                kind: Kind::Scope,
                name,
            });
        }
        b"macro_rules" => {
            cursor.eat(b"!");
            Kind::Function
        }
        b"impl" => return rust_impl(cursor),
        _ => return None,
    };
    if !cursor.line.starts_with(b" ") {
        return None;
    }
    found(kind, cursor.word())
}

fn rust_impl(mut cursor: Cursor<'_>) -> Option<Found<'_>> {
    if !matches!(cursor.line.first(), Some(b' ' | b'<')) {
        return None;
    }
    cursor.group(b'<', b'>');
    let target = memchr::memmem::rfind(cursor.line, b" for ")
        .filter(|at| cursor.line.get(at + 5) != Some(&b'<'));
    if let Some(at) = target {
        cursor.line = &cursor.line[at + 5..];
    }
    let end = cursor
        .line
        .iter()
        .position(|byte| matches!(byte, b'<' | b'{'))
        .unwrap_or(cursor.line.len());
    let target = cursor.line[..end].trim_ascii();
    let target = target.split(u8::is_ascii_whitespace).next()?;
    let name = target.rsplit(|byte| !is_word(*byte)).next()?;
    found(Kind::Scope, name)
}

fn kotlin(mut cursor: Cursor<'_>) -> Option<Found<'_>> {
    cursor.attributes();
    let mut word = cursor.word();
    while KOTLIN_MODIFIERS.contains(&word) {
        cursor.skip_space();
        cursor.attributes();
        word = cursor.word();
    }
    let kind = match word {
        b"fun" => {
            cursor.skip_space();
            if cursor.eat(b"interface ") {
                Kind::Type
            } else {
                Kind::Function
            }
        }
        b"class" | b"interface" | b"object" => Kind::Type,
        b"val" | b"var" | b"typealias" => Kind::Value,
        b"companion" => return found(Kind::Scope, b"companion"),
        _ => return None,
    };
    cursor.group(b'<', b'>');
    let mut name = cursor.quoted().unwrap_or_else(|| cursor.word());
    loop {
        cursor.eat(b"?");
        if cursor.line.first() == Some(&b'<') {
            cursor.group(b'<', b'>');
            cursor.eat(b"?");
        }
        if !cursor.eat(b".") {
            break;
        }
        name = cursor.quoted().unwrap_or_else(|| cursor.word());
    }
    found(kind, name)
}

fn script<'a>(mut cursor: Cursor<'a>, container: Option<Kind>) -> Option<Found<'a>> {
    cursor.attributes();
    let start = cursor.line;
    let mut word = cursor.word();
    while SCRIPT_MODIFIERS.contains(&word) && cursor.line.starts_with(b" ") {
        word = cursor.word();
    }
    let has_space = matches!(cursor.line.first(), Some(b' ' | b'*'));
    let kind = match word {
        b"function" => {
            cursor.skip_space();
            cursor.eat(b"*");
            Some(Kind::Function)
        }
        b"class" | b"interface" | b"enum" | b"namespace" => Some(Kind::Type),
        b"const" | b"let" | b"var" => {
            let is_function = [b"=> ".as_slice(), b"= function", b"= async function"]
                .iter()
                .any(|part| memchr::memmem::find(cursor.line, part).is_some())
                || cursor.line.ends_with(b"=>")
                || cursor.line.ends_with(b"= (")
                || cursor.line.ends_with(b"= async (");
            let rest = cursor.line.trim_ascii_start();
            let is_enum = word == b"const" && rest.starts_with(b"enum ");
            if is_enum {
                cursor.word();
                Some(Kind::Type)
            } else if is_function && container.is_none_or(Kind::has_members) {
                Some(Kind::Function)
            } else {
                Some(Kind::Value)
            }
        }
        b"type" => Some(Kind::Value),
        _ => None,
    };
    if let Some(kind) = kind
        && has_space
    {
        let name = cursor.word();
        let is_alias =
            word != b"type" || matches!(cursor.line.trim_ascii_start().first(), Some(b'=' | b'<'));
        return (is_alias && !name.is_empty()).then_some(Found { kind, name });
    }
    let can_hold = matches!(container, Some(Kind::Type | Kind::Value));
    let is_method = can_hold
        && !CONTROL.contains(&word)
        && cursor.line.starts_with(b"(")
        && matches!(start.last(), Some(b'{' | b'('));
    is_method.then_some(Found {
        kind: Kind::Function,
        name: word,
    })
}

fn python(mut cursor: Cursor<'_>) -> Option<Found<'_>> {
    let mut word = cursor.word();
    if word == b"async" {
        word = cursor.word();
    }
    match word {
        b"def" => found(Kind::Function, cursor.word()),
        b"class" => found(Kind::Type, cursor.word()),
        _ => constant(word, cursor.line),
    }
}

fn constant<'a>(word: &'a [u8], rest: &[u8]) -> Option<Found<'a>> {
    let rest = rest.trim_ascii_start();
    let is_assigned = rest.starts_with(b"=") && !rest.starts_with(b"==") || rest.starts_with(b":");
    let is_loud =
        word.len() > 3 && word[0].is_ascii_uppercase() && !word.iter().any(u8::is_ascii_lowercase);
    (is_loud && is_assigned).then_some(Found {
        kind: Kind::Value,
        name: word,
    })
}

fn shell(mut cursor: Cursor<'_>) -> Option<Found<'_>> {
    let mut word = cursor.word();
    if word == b"function" {
        return found(Kind::Function, cursor.word());
    }
    while matches!(word, b"export" | b"readonly" | b"declare") {
        word = cursor.word();
    }
    while cursor.line.starts_with(b"-") {
        cursor.eat(b"-");
        cursor.word();
        word = &word[..0];
    }
    if cursor.line.trim_ascii_start().starts_with(b"()") {
        return found(Kind::Function, word);
    }
    cursor
        .line
        .starts_with(b"=")
        .then(|| constant(word, cursor.line))?
}

fn c(mut cursor: Cursor<'_>, depth: usize) -> Option<Found<'_>> {
    if cursor.eat(b"#define ") {
        return found(Kind::Value, cursor.word());
    }
    let line = cursor.line;
    if depth > 0 || line.starts_with(b"#") {
        return None;
    }
    let mut word = cursor.word();
    while matches!(word, b"typedef" | b"static" | b"const" | b"extern") {
        word = cursor.word();
    }
    if matches!(word, b"struct" | b"enum" | b"union" | b"class") {
        let name = cursor.word();
        let rest = cursor.line.trim_ascii_start();
        if !name.is_empty() && (rest.is_empty() || rest.starts_with(b"{")) {
            return found(Kind::Type, name);
        }
    }
    if CONTROL.contains(&word) {
        return None;
    }
    let end = line
        .iter()
        .position(|byte| matches!(byte, b'(' | b'=' | b'[' | b';'))?;
    let is_value = line[end] != b'(';
    if line[end] == b';' || !is_value && line.ends_with(b";") {
        return None;
    }
    let head = line[..end].trim_ascii_end();
    let start = head.iter().rposition(|byte| !is_word(*byte));
    let start = start.map_or(0, |start| start + 1);
    let kind = if is_value {
        Kind::Value
    } else {
        Kind::Function
    };
    (!CONTROL.contains(&&head[start..])).then_some(Found {
        kind,
        name: &head[start..],
    })
}

fn proto(mut cursor: Cursor<'_>) -> Option<Found<'_>> {
    let kind = match cursor.word() {
        b"message" | b"enum" | b"service" => Kind::Type,
        b"rpc" => Kind::Function,
        _ => return None,
    };
    if !cursor.line.starts_with(b" ") {
        return None;
    }
    let name = cursor.word();
    let next = cursor.line.trim_ascii_start().first();
    (next.is_none() || matches!(next, Some(b'{' | b'('))).then_some(Found { kind, name })
}
