use memchr::memchr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    Rust,
    Kotlin,
    Script,
    Python,
    Shell,
    C,
    Proto,
    Yaml,
    Toml,
    Other,
}

impl Language {
    #[must_use]
    pub fn of(path: &str, text: &[u8]) -> Self {
        let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
        let Some((_, extension)) = name.rsplit_once('.') else {
            return Self::of_shebang(text);
        };
        match extension {
            "rs" => Self::Rust,
            "kt" | "kts" => Self::Kotlin,
            "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => Self::Script,
            "py" | "pyi" => Self::Python,
            "sh" | "bash" | "zsh" => Self::Shell,
            "c" | "h" | "cc" | "cpp" | "hpp" => Self::C,
            "proto" => Self::Proto,
            "yaml" | "yml" => Self::Yaml,
            "toml" => Self::Toml,
            _ => Self::Other,
        }
    }

    fn of_shebang(text: &[u8]) -> Self {
        let line = &text[..memchr(b'\n', text).unwrap_or(text.len())];
        if !line.starts_with(b"#!") {
            Self::Other
        } else if line.windows(6).any(|part| part == b"python") {
            Self::Python
        } else if line.windows(4).any(|part| part == b"node") {
            Self::Script
        } else if line.windows(2).any(|part| part == b"sh") {
            Self::Shell
        } else {
            Self::Other
        }
    }

    pub(crate) const fn has_names(self) -> bool {
        !matches!(self, Self::Yaml | Self::Toml | Self::Other)
    }

    const fn has_brackets(self) -> bool {
        self.has_names() && !matches!(self, Self::Shell)
    }

    const fn has_hash_comments(self) -> bool {
        matches!(self, Self::Python | Self::Shell | Self::Yaml | Self::Toml)
    }

    pub(super) fn is_comment(self, line: &[u8]) -> bool {
        if self.has_hash_comments() {
            line.starts_with(b"#") && !line.starts_with(b"#!")
        } else {
            [b"//".as_slice(), b"/*", b"* ", b"*/"]
                .iter()
                .any(|start| line.starts_with(start))
                || line == b"*"
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Text {
    Comment { depth: u32 },
    Raw { hashes: usize },
    Quoted { quote: u8, triple: bool },
}

#[derive(Debug, Default)]
pub(super) struct Shape {
    pub(super) code: Vec<u8>,
    pub(super) depths: Vec<u32>,
    pub(super) in_text: Vec<bool>,
    pub(super) is_sound: bool,
}

struct Lexer<'a> {
    text: &'a [u8],
    language: Language,
    shape: Shape,
    at: usize,
    depth: u32,
    is_balanced: bool,
    open: Option<Text>,
    outer: Vec<(Text, u32)>,
    last: u8,
}

impl Shape {
    pub(super) fn read(text: &[u8], language: Language) -> Self {
        if !language.has_brackets() {
            return Self {
                code: text.to_vec(),
                ..Self::default()
            };
        }
        let mut lexer = Lexer {
            text,
            language,
            shape: Self {
                code: text.to_vec(),
                depths: vec![0],
                in_text: vec![false],
                is_sound: false,
            },
            at: 0,
            depth: 0,
            is_balanced: true,
            open: None,
            outer: Vec::new(),
            last: b'\n',
        };
        while lexer.at < text.len() {
            match lexer.open {
                Some(open) => lexer.read_text(open),
                None => lexer.read_code(),
            }
        }
        let is_closed = lexer.open.is_none() && lexer.outer.is_empty();
        lexer.shape.is_sound = lexer.is_balanced && is_closed && lexer.depth == 0;
        lexer.shape
    }
}

impl Lexer<'_> {
    fn rest(&self) -> &[u8] {
        &self.text[self.at..]
    }

    fn newline(&mut self) {
        self.at += 1;
        self.shape.depths.push(self.depth);
        self.shape
            .in_text
            .push(self.open.is_some() || !self.outer.is_empty());
    }

    fn blank(&mut self, bytes: usize) {
        for _ in 0..bytes {
            match self.text.get(self.at) {
                Some(b'\n') => self.newline(),
                Some(_) => {
                    self.shape.code[self.at] = b' ';
                    self.at += 1;
                }
                None => return,
            }
        }
    }

    fn start(&mut self, open: Text, bytes: usize) {
        self.open = Some(open);
        self.last = b'"';
        self.blank(bytes);
    }

    fn read_code(&mut self) {
        let byte = self.text[self.at];
        match byte {
            b'\n' => return self.newline(),
            b' ' | b'\t' | b'\r' => {
                self.at += 1;
                return;
            }
            b'#' if self.language.has_hash_comments() => return self.skip_line(),
            b'/' if self.language != Language::Python => match self.text.get(self.at + 1) {
                Some(b'/') => return self.skip_line(),
                Some(b'*') => return self.start(Text::Comment { depth: 1 }, 2),
                _ => {
                    if let Some(length) = self.regex() {
                        self.last = b'"';
                        return self.blank(length);
                    }
                }
            },
            b'r' if self.language == Language::Rust => {
                let hashes = count(&self.rest()[1..], b'#');
                let before = self.at.checked_sub(1).map_or(b' ', |at| self.text[at]);
                if self.rest().get(1 + hashes) == Some(&b'"')
                    && (!is_word(before) || before == b'b')
                {
                    return self.start(Text::Raw { hashes }, hashes + 2);
                }
            }
            b'"' | b'`' | b'\'' => {
                if self.read_quote(byte) {
                    return;
                }
            }
            b'(' | b'[' | b'{' => self.depth += 1,
            b')' | b']' | b'}' => {
                if byte == b'}'
                    && let Some(&(text, depth)) = self.outer.last()
                    && depth == self.depth
                {
                    self.outer.pop();
                    self.open = Some(text);
                    self.at += 1;
                    return;
                }
                self.is_balanced &= self.depth > 0;
                self.depth = self.depth.saturating_sub(1);
            }
            _ => {}
        }
        self.last = byte;
        self.at += 1;
    }

    fn skip_line(&mut self) {
        let length = memchr(b'\n', self.rest()).unwrap_or(self.rest().len());
        self.blank(length);
    }

    fn read_quote(&mut self, quote: u8) -> bool {
        let language = self.language;
        if quote == b'`' && language != Language::Script {
            let line = &self.rest()[1..];
            let end = line
                .iter()
                .position(|byte| matches!(byte, b'`' | b'\n'))
                .unwrap_or(line.len());
            self.at += end + 1;
            if self.text.get(self.at) == Some(&b'`') {
                self.at += 1;
            }
            return true;
        }
        if quote == b'\'' && language == Language::Rust {
            if let Some(length) = rust_char(self.rest()) {
                self.last = b'"';
                self.blank(length);
                return true;
            }
            return false;
        }
        let triple = matches!(language, Language::Python | Language::Kotlin)
            && count(self.rest(), quote) >= 3
            && (quote == b'"' || language == Language::Python);
        self.start(Text::Quoted { quote, triple }, if triple { 3 } else { 1 });
        true
    }

    fn read_text(&mut self, open: Text) {
        let byte = self.text[self.at];
        match open {
            Text::Comment { depth } => {
                let nests = matches!(self.language, Language::Rust | Language::Kotlin);
                if self.rest().starts_with(b"*/") {
                    self.open = (depth > 1).then(|| Text::Comment { depth: depth - 1 });
                    self.blank(2);
                } else if nests && self.rest().starts_with(b"/*") {
                    self.open = Some(Text::Comment { depth: depth + 1 });
                    self.blank(2);
                } else {
                    self.blank(1);
                }
            }
            Text::Raw { hashes } => {
                if byte == b'"' && count(&self.rest()[1..], b'#') >= hashes {
                    self.open = None;
                    self.blank(hashes + 1);
                } else {
                    self.blank(1);
                }
            }
            Text::Quoted { quote, triple } => self.read_quoted(byte, quote, triple),
        }
    }

    fn read_quoted(&mut self, byte: u8, quote: u8, triple: bool) {
        let language = self.language;
        let is_multiline = triple
            || quote == b'`'
            || quote == b'"' && matches!(language, Language::Rust | Language::Shell);
        let interpolates = match language {
            Language::Kotlin => quote == b'"',
            Language::Script => quote == b'`',
            _ => false,
        };
        if byte == b'\\' && !(triple && language == Language::Kotlin) {
            self.blank(2);
        } else if byte == quote && (!triple || count(self.rest(), quote) >= 3) {
            let run = count(self.rest(), quote);
            self.open = None;
            self.blank(match (triple, language) {
                (true, Language::Kotlin) => run,
                (true, _) => 3,
                _ => 1,
            });
        } else if byte == b'\n' && !is_multiline {
            self.open = None;
            self.newline();
        } else if interpolates && self.rest().starts_with(b"${") {
            self.outer
                .push((Text::Quoted { quote, triple }, self.depth));
            self.open = None;
            self.blank(2);
            self.last = b'{';
        } else {
            self.blank(1);
        }
    }

    fn regex(&self) -> Option<usize> {
        if self.language != Language::Script {
            return None;
        }
        let is_operand = if is_word(self.last) {
            let before = self.text[..self.at].trim_ascii_end();
            let start = before.iter().rposition(|byte| !is_word(*byte));
            let word = &before[start.map_or(0, |start| start + 1)..];
            !matches!(word, b"return" | b"typeof" | b"case" | b"in" | b"of")
        } else {
            matches!(self.last, b')' | b']' | b'}' | b'"')
        };
        if is_operand {
            return None;
        }
        let mut in_class = false;
        let mut bytes = self.rest().iter().enumerate().skip(1);
        while let Some((at, byte)) = bytes.next() {
            match byte {
                b'\n' => return None,
                b'\\' => drop(bytes.next()),
                b'[' => in_class = true,
                b']' => in_class = false,
                b'/' if !in_class => return Some(at + 1),
                _ => {}
            }
        }
        None
    }
}

fn rust_char(text: &[u8]) -> Option<usize> {
    if text.get(1) == Some(&b'\\') {
        let end = text.iter().skip(3).take(10).position(|byte| *byte == b'\'');
        return end.map(|end| end + 4);
    }
    let width = match text.get(1)? {
        0..=0x7F => 1,
        0x80..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    };
    (text.get(1 + width) == Some(&b'\'')).then_some(width + 2)
}

fn count(text: &[u8], byte: u8) -> usize {
    text.iter().take_while(|other| **other == byte).count()
}

pub const fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}
