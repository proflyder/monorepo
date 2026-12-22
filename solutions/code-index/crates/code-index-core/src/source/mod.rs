mod changes;
mod copy;
mod fingerprint;
mod rules;
mod walk;

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ignore::overrides::{Override, OverrideBuilder};
use memchr::memmem;
use xxhash_rust::xxh3::xxh3_64;

pub use changes::{Candidate, Changes};
pub use copy::{WorkingCopy, linked_copies};
pub(crate) use fingerprint::Clock;
pub use fingerprint::Fingerprint;
pub(crate) use rules::Rules;
pub use rules::git;
pub use walk::{Excluded, Listing, Reason};

use crate::error::{Error, Result};
use crate::text::digest;
use rules::GitDirs;

pub const MAX_FILE_BYTES: u64 = 400_000;
const RACY_WINDOW: Duration = Duration::from_secs(2);
const READ_ATTEMPTS: usize = 3;
const EXCLUSIONS_VERSION: &str = "2";

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

#[derive(Debug)]
pub struct Source {
    root: PathBuf,
    git: GitDirs,
    globs: Override,
    rules_hash: u64,
    racy_window: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    Text,
    Binary,
    TooLarge,
    PrivateKey,
    Unreadable,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Loaded {
    pub(crate) fingerprint: Fingerprint,
    pub(crate) hash: u64,
    pub(crate) content: Content,
}

impl Source {
    pub fn open(root: &Path, options: &Options) -> Result<Self> {
        let root = root.canonicalize().map_err(Error::io(root))?;
        let git = GitDirs::find(&root)?;
        let mut globs = OverrideBuilder::new("");
        let include = options.include.iter().cloned();
        let exclude = options.exclude.iter().map(|glob| format!("!{glob}"));
        for glob in include.chain(exclude) {
            globs
                .add(&glob)
                .map_err(|error| Error::Glob(error.to_string()))?;
        }
        let globs = globs
            .build()
            .map_err(|error| Error::Glob(error.to_string()))?;
        let mut parts = vec![EXCLUSIONS_VERSION, "include"];
        parts.extend(options.include.iter().map(String::as_str));
        parts.push("exclude");
        parts.extend(options.exclude.iter().map(String::as_str));
        Ok(Self {
            root,
            git,
            globs,
            rules_hash: digest(&parts),
            racy_window: RACY_WINDOW,
        })
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub const fn rules_hash(&self) -> u64 {
        self.rules_hash
    }

    pub fn list(&self) -> Result<Listing> {
        let clock = Clock::now(self.racy_window);
        walk::list(self, Rules::read(self, clock)?, clock)
    }

    fn list_after(&self, known: &Rules) -> Result<(Listing, Option<String>)> {
        match self.list() {
            Err(Error::Git { message, .. }) => {
                let mut rules = known.clone();
                rules
                    .tracked_ignored
                    .retain(|path| walk::reason(self, path).is_none());
                let clock = Clock::now(self.racy_window);
                Ok((walk::list(self, rules, clock)?, Some(message)))
            }
            listing => Ok((listing?, None)),
        }
    }

    pub fn text(&self, path: &str, hash: u64, buffer: &mut Vec<u8>) -> Result<bool> {
        if !self.contains(path) {
            return Ok(false);
        }
        let loaded = self.load(path, buffer)?;
        Ok(loaded.is_some_and(|loaded| loaded.content == Content::Text && loaded.hash == hash))
    }

    pub fn content(&self, path: &str, buffer: &mut Vec<u8>) -> Result<Option<Content>> {
        Ok(self.load(path, buffer)?.map(|loaded| loaded.content))
    }

    #[cfg(test)]
    pub(crate) const fn trust_timestamps(&mut self) {
        self.racy_window = Duration::ZERO;
    }

    fn contains(&self, path: &str) -> bool {
        let full = self.root.join(path);
        is_plain(path)
            && full
                .parent()
                .and_then(|parent| parent.canonicalize().ok())
                .is_some_and(|parent| parent.starts_with(&self.root))
    }

    fn has_real_parents(&self, path: &str) -> bool {
        memchr::memchr_iter(b'/', path.as_bytes()).all(|end| {
            self.root
                .join(&path[..end])
                .symlink_metadata()
                .is_ok_and(|metadata| metadata.is_dir())
        })
    }

    pub(crate) fn load(&self, path: &str, buffer: &mut Vec<u8>) -> Result<Option<Loaded>> {
        buffer.clear();
        if !is_plain(path) {
            return Ok(None);
        }
        let full = self.root.join(path);
        let mut attempt = 0;
        loop {
            attempt += 1;
            let Some(before) = Fingerprint::of_file(&full) else {
                return Ok(None);
            };
            let skipped = |content| Loaded {
                fingerprint: before,
                hash: 0,
                content,
            };
            if before.size() > MAX_FILE_BYTES {
                return Ok(Some(skipped(Content::TooLarge)));
            }
            let Ok(after) = read_file(&full, buffer) else {
                if Fingerprint::of_file(&full).is_none() {
                    return Ok(None);
                }
                buffer.clear();
                return Ok(Some(skipped(Content::Unreadable)));
            };
            if after != Some(before) && attempt < READ_ATTEMPTS {
                continue;
            }
            let content = classify(buffer);
            let fingerprint = if after == Some(before) {
                before
            } else {
                before.untrusted()
            };
            let hash = xxh3_64(buffer);
            if content != Content::Text {
                buffer.clear();
            }
            return Ok(Some(Loaded {
                fingerprint,
                hash,
                content,
            }));
        }
    }
}

fn read_file(path: &Path, buffer: &mut Vec<u8>) -> std::io::Result<Option<Fingerprint>> {
    buffer.clear();
    let file = File::open(path)?;
    (&file).take(MAX_FILE_BYTES + 1).read_to_end(buffer)?;
    Ok(Fingerprint::of_metadata(&file.metadata()?))
}

fn is_plain(path: &str) -> bool {
    !path.is_empty()
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn classify(text: &[u8]) -> Content {
    if text.len() as u64 > MAX_FILE_BYTES {
        Content::TooLarge
    } else if memchr::memchr(0, text).is_some() {
        Content::Binary
    } else if has_private_key(text) {
        Content::PrivateKey
    } else {
        Content::Text
    }
}

fn has_private_key(text: &[u8]) -> bool {
    const LABEL_LIMIT: usize = 40;
    const KEY_RUN: usize = 24;
    const BEGIN: &[u8] = b"-----BEGIN ";
    memmem::find_iter(text, BEGIN).any(|at| {
        let label = &text[at + BEGIN.len()..];
        let Some(end) = memmem::find(&label[..label.len().min(LABEL_LIMIT)], b"-----") else {
            return false;
        };
        if !label[..end].ends_with(b"PRIVATE KEY") && !label[..end].ends_with(b"PRIVATE KEY BLOCK")
        {
            return false;
        }
        let line = memchr::memrchr(b'\n', &text[..at]).map_or(0, |newline| newline + 1);
        let mut rest = &label[end + 5..];
        let ends_line = matches!(rest.first(), None | Some(b'\n' | b'\r'));
        if ends_line && text[line..at].iter().all(u8::is_ascii_whitespace) {
            return true;
        }
        loop {
            rest = match rest {
                [b'\\', b'n' | b'r', tail @ ..] | [b' ' | b'\t' | b'\r' | b'\n', tail @ ..] => tail,
                _ => break,
            };
        }
        let run = rest
            .iter()
            .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
            .count();
        run >= KEY_RUN
    })
}
