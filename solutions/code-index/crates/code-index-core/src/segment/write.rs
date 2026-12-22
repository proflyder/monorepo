use std::collections::BinaryHeap;
use std::collections::binary_heap::PeekMut;
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use xxhash_rust::xxh3::xxh3_64;

use super::BuildStats;
use super::codec::{
    DICT_BLOCK, HEADER_BYTES, Header, PAGE_BYTES, Section, Span, TERM_RECORD, put_name,
    put_posting, put_string, put_varint,
};
use super::corpus::{Cursor, MAX_CHUNKS, Part};
use crate::error::{Error, Result};
use crate::source::{Fingerprint, Listing, Rules, Source};

struct Pages {
    file: File,
    page: Vec<u8>,
    hashes: Vec<u8>,
    offset: u64,
    start: u64,
}

impl Pages {
    fn write(&mut self, mut bytes: &[u8]) -> std::io::Result<()> {
        while !bytes.is_empty() {
            let (head, tail) = bytes.split_at(bytes.len().min(PAGE_BYTES - self.page.len()));
            self.page.extend_from_slice(head);
            bytes = tail;
            if self.page.len() == PAGE_BYTES {
                self.flush()?;
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if !self.page.is_empty() {
            self.hashes
                .extend_from_slice(&xxh3_64(&self.page).to_le_bytes());
            self.file.write_all(&self.page)?;
            self.offset += self.page.len() as u64;
            self.page.clear();
        }
        Ok(())
    }

    fn finish_section(&mut self) -> std::io::Result<Span> {
        self.flush()?;
        let span = Span {
            offset: self.start,
            length: self.offset - self.start,
        };
        self.start = self.offset;
        Ok(span)
    }

    fn section(&mut self, bytes: &[u8]) -> std::io::Result<Span> {
        self.write(bytes)?;
        self.finish_section()
    }
}

pub(super) fn write(
    source: &Source,
    listing: Listing,
    parts: &[Part],
    output: &Path,
) -> Result<BuildStats> {
    let failed = || Error::io(output);
    let chunks: u64 = parts.iter().map(|part| part.lengths.len() as u64).sum();
    if chunks > MAX_CHUNKS {
        return Err(Error::TooLarge("chunks"));
    }
    let mut header = Header {
        rules_hash: source.rules_hash(),
        files: parts.iter().map(|part| part.files.len() as u32).sum(),
        dirs: listing.dirs.len() as u32,
        chunks: chunks as u32,
        total_length: parts
            .iter()
            .flat_map(|part| &part.lengths)
            .map(|length| u64::from(*length))
            .sum(),
        ..Header::default()
    };

    let mut file = create(output).map_err(failed())?;
    file.write_all(&[0; HEADER_BYTES]).map_err(failed())?;
    let mut pages = Pages {
        file,
        page: Vec::with_capacity(PAGE_BYTES),
        hashes: Vec::new(),
        offset: HEADER_BYTES as u64,
        start: HEADER_BYTES as u64,
    };
    let sections = [
        (Section::Rules, encode_rules(&listing.rules)),
        (Section::Dirs, encode_dirs(&listing.dirs)?),
        (Section::Files, encode_files(&listing.files, parts)?),
        (Section::Lengths, encode_lengths(parts)),
    ];
    drop(listing);
    for (section, bytes) in sections {
        header.sections[section as usize] = pages.section(&bytes).map_err(failed())?;
    }
    let mut terms = Terms::default();
    let postings = write_postings(parts, &mut terms, &mut pages, output)?;
    let term_count = terms.count;
    header.sections[Section::Postings as usize] = postings;
    let index = terms.index()?;
    header.term_blocks = terms.starts.len() as u32;
    header.sections[Section::TermIndex as usize] = pages.section(&index).map_err(failed())?;
    header.sections[Section::Terms as usize] = pages.section(&terms.blocks).map_err(failed())?;

    let hashes = pages.hashes;
    header.checksums = Span {
        offset: pages.offset,
        length: hashes.len() as u64,
    };
    header.checksums_hash = xxh3_64(&hashes);
    let mut file = pages.file;
    file.write_all(&hashes).map_err(failed())?;
    file.seek(SeekFrom::Start(0)).map_err(failed())?;
    file.write_all(&header.encode()).map_err(failed())?;
    file.sync_all().map_err(failed())?;
    Ok(BuildStats {
        files: header.files,
        chunks: header.chunks,
        terms: term_count,
        bytes: header.checksums.offset + header.checksums.length,
    })
}

fn create(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

fn encode_rules(rules: &Rules) -> Vec<u8> {
    let mut out = vec![u8::from(rules.ignore_case)];
    put_string(&mut out, &rules.excludes_file);
    out.extend_from_slice(&rules.index.to_bytes());
    put_varint(&mut out, rules.files.len() as u32);
    for (path, fingerprint) in &rules.files {
        put_string(&mut out, path);
        out.extend_from_slice(&fingerprint.to_bytes());
    }
    put_varint(&mut out, rules.tracked_ignored.len() as u32);
    for path in &rules.tracked_ignored {
        put_string(&mut out, path);
    }
    out
}

fn encode_dirs(dirs: &[(String, Fingerprint)]) -> Result<Vec<u8>> {
    let mut rows = Vec::new();
    let mut paths = Vec::new();
    for (path, fingerprint) in dirs {
        paths.extend_from_slice(path.as_bytes());
        rows.extend_from_slice(&fingerprint.to_bytes());
        rows.extend_from_slice(&end_of(&paths)?);
    }
    rows.append(&mut paths);
    Ok(rows)
}

fn encode_files(names: &[String], parts: &[Part]) -> Result<Vec<u8>> {
    let mut rows = Vec::new();
    let mut paths = Vec::new();
    let mut chunks = 0_u32;
    for file in parts.iter().flat_map(|part| &part.files) {
        chunks += file.chunks;
        paths.extend_from_slice(names[file.path as usize].as_bytes());
        rows.extend_from_slice(&file.fingerprint.to_bytes());
        rows.extend_from_slice(&end_of(&paths)?);
        rows.extend_from_slice(&chunks.to_le_bytes());
        rows.extend_from_slice(&file.hash.to_le_bytes());
    }
    rows.append(&mut paths);
    Ok(rows)
}

fn end_of(paths: &[u8]) -> Result<[u8; 4]> {
    u32::try_from(paths.len())
        .map(u32::to_le_bytes)
        .map_err(|_| Error::TooLarge("paths"))
}

fn encode_lengths(parts: &[Part]) -> Vec<u8> {
    parts
        .iter()
        .flat_map(|part| &part.lengths)
        .flat_map(|length| length.to_le_bytes())
        .collect()
}

fn write_postings(
    parts: &[Part],
    terms: &mut Terms,
    pages: &mut Pages,
    output: &Path,
) -> Result<Span> {
    let mut heap = BinaryHeap::with_capacity(parts.len());
    let mut first_documents = Vec::with_capacity(parts.len());
    let mut next_document = 0;
    for (index, part) in (0..).zip(parts) {
        first_documents.push(next_document);
        next_document += part.lengths.len() as u32;
        heap.extend(Cursor::start(index, &part.run)?);
    }
    let mut name = Vec::new();
    let mut head = Vec::new();
    let mut list = PostingList::default();
    while let Some(mut cursor) = heap.peek_mut() {
        if cursor.term != name {
            terms.push(&name, &mut list);
            name.clone_from(&cursor.term);
        }
        let shift = first_documents[cursor.part as usize];
        head.clear();
        put_posting(
            &mut head,
            shift + cursor.first - list.last,
            cursor.first_count,
        );
        pages.write(&head).map_err(Error::io(output))?;
        pages.write(cursor.rest).map_err(Error::io(output))?;
        list.length += (head.len() + cursor.rest.len()) as u32;
        list.documents += cursor.documents;
        list.last = shift + cursor.last;
        if !cursor.advance()? {
            PeekMut::pop(cursor);
        }
    }
    terms.push(&name, &mut list);
    pages.finish_section().map_err(Error::io(output))
}

#[derive(Default)]
struct PostingList {
    offset: u64,
    length: u32,
    documents: u32,
    last: u32,
}

#[derive(Default)]
struct Terms {
    blocks: Vec<u8>,
    starts: Vec<(usize, u64)>,
    firsts: Vec<u8>,
    first_ends: Vec<usize>,
    previous: Vec<u8>,
    count: u32,
}

impl Terms {
    fn push(&mut self, name: &[u8], list: &mut PostingList) {
        if list.documents == 0 {
            return;
        }
        let is_first = (self.count as usize).is_multiple_of(DICT_BLOCK);
        if is_first {
            self.starts.push((self.blocks.len(), list.offset));
            self.firsts.extend_from_slice(name);
            self.first_ends.push(self.firsts.len());
        } else {
            put_name(&mut self.blocks, &self.previous, name);
        }
        put_varint(&mut self.blocks, list.documents);
        put_varint(&mut self.blocks, list.length);
        self.previous.clear();
        self.previous.extend_from_slice(name);
        self.count += 1;
        *list = PostingList {
            offset: list.offset + u64::from(list.length),
            ..PostingList::default()
        };
    }

    fn index(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(self.starts.len() * TERM_RECORD + self.firsts.len());
        for ((block, postings), first) in self.starts.iter().zip(&self.first_ends) {
            let block = u32::try_from(*block).map_err(|_| Error::TooLarge("dictionary"))?;
            out.extend_from_slice(&(*first as u32).to_le_bytes());
            out.extend_from_slice(&block.to_le_bytes());
            out.extend_from_slice(&postings.to_le_bytes());
        }
        out.extend_from_slice(&self.firsts);
        Ok(out)
    }
}
