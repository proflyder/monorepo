use std::fs::File;
use std::ops::Range;
use std::path::{Path, PathBuf};

use xxhash_rust::xxh3::xxh3_64;

use super::codec::{
    DIR_RECORD, FILE_RECORD, HEADER_BYTES, Header, PAGE_BYTES, Reader, Section, Span, TERM_RECORD,
    corrupt_unless, pages,
};
use crate::error::{Error, Result};
use crate::source::{Fingerprint, Rules};
use crate::text::{Code, NAME_MARK};

#[derive(Debug)]
pub struct Segment {
    path: PathBuf,
    file: File,
    header: Header,
    checksums: Vec<u8>,
    rules: Rules,
    dirs: Table,
    files: Table,
    lengths: Vec<u8>,
    terms: Table,
}

impl Segment {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).map_err(Error::io(path))?;
        let length = file.metadata().map_err(Error::io(path))?.len();
        corrupt_unless(length >= HEADER_BYTES as u64, "unexpected end")?;
        let mut head = vec![0; HEADER_BYTES];
        read_at(&file, &mut head, 0).map_err(Error::io(path))?;
        let header = Header::decode(&head, length)?;
        let expected: usize = header.sections.iter().map(|span| pages(span.length)).sum();
        corrupt_unless(header.checksums.length == expected as u64 * 8, "checksums")?;
        let mut checksums = vec![0; expected * 8];
        read_at(&file, &mut checksums, header.checksums.offset).map_err(Error::io(path))?;
        corrupt_unless(xxh3_64(&checksums) == header.checksums_hash, "checksums")?;

        let mut segment = Self {
            path: path.to_path_buf(),
            file,
            header,
            checksums,
            rules: Rules::default(),
            dirs: Table::default(),
            files: Table::default(),
            lengths: Vec::new(),
            terms: Table::default(),
        };
        segment.rules = decode_rules(&segment.section(Section::Rules)?)?;
        let dirs = segment.section(Section::Dirs)?;
        segment.dirs = Table::new(dirs, header.dirs as usize, DIR_RECORD, 32)?;
        let files = segment.section(Section::Files)?;
        segment.files = Table::new(files, header.files as usize, FILE_RECORD, 32)?;
        segment.lengths = segment.section(Section::Lengths)?;
        segment.check_chunks()?;
        let terms = segment.section(Section::TermIndex)?;
        segment.terms = Table::new(terms, header.term_blocks as usize, TERM_RECORD, 0)?;
        Ok(segment)
    }

    fn check_chunks(&self) -> Result<()> {
        corrupt_unless(
            self.lengths.len() == self.header.chunks as usize * 4,
            "chunk table",
        )?;
        let mut previous = 0;
        for file in 0..self.header.files {
            let end = self.chunk_end(file);
            corrupt_unless(end >= previous, "chunk table")?;
            previous = end;
        }
        corrupt_unless(previous == self.header.chunks, "chunk table")?;
        let total = (0..self.header.chunks)
            .map(|chunk| u64::from(self.chunk_length(chunk)))
            .sum::<u64>();
        corrupt_unless(total == self.header.total_length, "chunk lengths")
    }

    #[must_use]
    pub const fn file_count(&self) -> u32 {
        self.header.files
    }

    #[must_use]
    pub const fn chunk_count(&self) -> u32 {
        self.header.chunks
    }

    #[must_use]
    pub const fn rules_hash(&self) -> u64 {
        self.header.rules_hash
    }

    pub(crate) const fn total_length(&self) -> u64 {
        self.header.total_length
    }

    pub(crate) const fn rules(&self) -> &Rules {
        &self.rules
    }

    pub(crate) const fn dir_count(&self) -> u32 {
        self.header.dirs
    }

    pub(crate) fn dir_path(&self, dir: u32) -> &str {
        self.dirs.name(dir)
    }

    pub(crate) fn dir_fingerprint(&self, dir: u32) -> Fingerprint {
        Fingerprint::from_bytes(self.dirs.row(dir))
    }

    pub(crate) fn find_dir(&self, path: &str) -> std::result::Result<u32, u32> {
        self.dirs.find(path.as_bytes())
    }

    pub(crate) fn dirs_under(&self, dir: &str) -> Range<u32> {
        self.dirs.under(dir)
    }

    pub(crate) fn file_path(&self, file: u32) -> &str {
        self.files.name(file)
    }

    pub(crate) fn file_fingerprint(&self, file: u32) -> Fingerprint {
        Fingerprint::from_bytes(self.files.row(file))
    }

    pub(crate) fn file_hash(&self, file: u32) -> u64 {
        let row = self.files.row(file);
        u64::from(u32_at(row, 40)) | (u64::from(u32_at(row, 44)) << 32)
    }

    pub(crate) fn find_file(&self, path: &str) -> std::result::Result<u32, u32> {
        self.files.find(path.as_bytes())
    }

    pub(crate) fn files_under(&self, dir: &str) -> Range<u32> {
        self.files.under(dir)
    }

    fn chunk_end(&self, file: u32) -> u32 {
        u32_at(self.files.row(file), 36)
    }

    pub(crate) fn chunks_of(&self, file: u32) -> Range<u32> {
        let start = file.checked_sub(1).map_or(0, |file| self.chunk_end(file));
        start..self.chunk_end(file)
    }

    #[inline]
    pub(crate) fn chunk_length(&self, chunk: u32) -> u32 {
        u32_at(&self.lengths, chunk as usize * 4)
    }

    pub(crate) fn postings(&self, term: &[u8], out: &mut Vec<(u32, Code)>) -> Result<()> {
        out.clear();
        let Some((documents, span)) = self.find_term(term)? else {
            return Ok(());
        };
        corrupt_unless(documents <= self.header.chunks, "posting count")?;
        let bytes = self.read(Section::Postings, span)?;
        let mut input = Reader::new(&bytes);
        out.reserve(documents as usize);
        let mut next = 0_u32;
        for index in 0..documents {
            let head = input.varint()?;
            let gap = head >> 1;
            let code = if head & 1 == 1 {
                Code::ONCE
            } else {
                Code::from_bits(input.varint()?)
            };
            let document = next.saturating_add(gap);
            corrupt_unless(
                document < self.header.chunks && !code.is_empty() && (gap > 0 || index == 0),
                "postings",
            )?;
            out.push((document, code));
            next = document;
        }
        corrupt_unless(input.is_empty(), "postings")
    }

    pub(crate) fn names(&self, mut emit: impl FnMut(&str)) -> Result<()> {
        let end = partition(self.terms.count, |block| {
            self.terms.name_bytes(block)[0] <= NAME_MARK
        });
        for block in 0..end {
            self.read_block(block, |name, _, _| {
                if let Some((&NAME_MARK, name)) = name.split_first()
                    && let Ok(name) = std::str::from_utf8(name)
                {
                    emit(name);
                }
                true
            })?;
        }
        Ok(())
    }

    fn find_term(&self, term: &[u8]) -> Result<Option<(u32, Span)>> {
        let block = match self.terms.find(term) {
            Ok(block) => block,
            Err(0) => return Ok(None),
            Err(next) => next - 1,
        };
        let mut found = None;
        self.read_block(block, |name, documents, span| {
            if name == term {
                found = Some((documents, span));
            }
            name < term
        })?;
        Ok(found)
    }

    fn read_block(
        &self,
        block: u32,
        mut goes_on: impl FnMut(&[u8], u32, Span) -> bool,
    ) -> Result<()> {
        let row = self.terms.row(block);
        let start = u64::from(u32_at(row, 4));
        let end = if block + 1 < self.terms.count {
            u64::from(u32_at(self.terms.row(block + 1), 4))
        } else {
            self.header.span(Section::Terms).length
        };
        let length = end.checked_sub(start).ok_or(Error::Corrupt("dictionary"))?;
        let bytes = self.read(
            Section::Terms,
            Span {
                offset: start,
                length,
            },
        )?;
        let mut input = Reader::new(&bytes);
        let mut name = self.terms.name_bytes(block).to_vec();
        let mut offset = u64::from(u32_at(row, 8)) | (u64::from(u32_at(row, 12)) << 32);
        let mut is_first = true;
        while !input.is_empty() {
            if !is_first {
                input.name(&mut name)?;
            }
            is_first = false;
            let (documents, length) = (input.varint()?, input.varint()?.into());
            if !goes_on(&name, documents, Span { offset, length }) {
                return Ok(());
            }
            offset = offset
                .checked_add(length)
                .ok_or(Error::Corrupt("dictionary"))?;
        }
        Ok(())
    }

    fn section(&self, section: Section) -> Result<Vec<u8>> {
        let length = self.header.span(section).length;
        self.read(section, Span { offset: 0, length })
    }

    fn read(&self, section: Section, wanted: Span) -> Result<Vec<u8>> {
        const PAGE: u64 = PAGE_BYTES as u64;
        let span = self.header.span(section);
        let end = wanted
            .offset
            .checked_add(wanted.length)
            .filter(|end| *end <= span.length)
            .ok_or(Error::Corrupt("section bounds"))?;
        if wanted.length == 0 {
            return Ok(Vec::new());
        }
        let first = wanted.offset / PAGE;
        let from = first * PAGE;
        let to = end.next_multiple_of(PAGE).min(span.length);
        let mut bytes = vec![0; (to - from) as usize];
        read_at(&self.file, &mut bytes, span.offset + from).map_err(Error::io(&self.path))?;
        let known = self
            .checksums
            .get((self.header.first_page(section) + first as usize) * 8..);
        let known = known.ok_or(Error::Corrupt("checksums"))?;
        for (page, hash) in bytes.chunks(PAGE_BYTES).zip(known.as_chunks::<8>().0) {
            corrupt_unless(xxh3_64(page).to_le_bytes() == *hash, "page checksum")?;
        }
        bytes.truncate((end - from) as usize);
        bytes.drain(..(wanted.offset - from) as usize);
        Ok(bytes)
    }
}

fn decode_rules(bytes: &[u8]) -> Result<Rules> {
    let mut input = Reader::new(bytes);
    let ignore_case = input.take(1)?[0] == 1;
    let excludes_file = input.string()?.to_owned();
    let index = Fingerprint::from_bytes(input.take(Fingerprint::BYTES)?);
    let count = input.varint()? as usize;
    let mut files = Vec::with_capacity(count.min(input.remaining()));
    for _ in 0..count {
        let path = input.string()?.to_owned();
        files.push((
            path,
            Fingerprint::from_bytes(input.take(Fingerprint::BYTES)?),
        ));
    }
    let count = input.varint()? as usize;
    let mut tracked_ignored = Vec::with_capacity(count.min(input.remaining()));
    for _ in 0..count {
        tracked_ignored.push(input.string()?.to_owned());
    }
    corrupt_unless(input.is_empty(), "rules")?;
    Ok(Rules {
        ignore_case,
        excludes_file,
        files,
        index,
        tracked_ignored,
    })
}

#[derive(Debug, Default)]
struct Table {
    bytes: Vec<u8>,
    count: u32,
    record: usize,
    end_at: usize,
}

impl Table {
    fn new(bytes: Vec<u8>, count: usize, record: usize, end_at: usize) -> Result<Self> {
        let names = count
            .checked_mul(record)
            .and_then(|rows| bytes.len().checked_sub(rows))
            .ok_or(Error::Corrupt("table size"))?;
        let table = Self {
            bytes,
            count: count as u32,
            record,
            end_at,
        };
        let mut previous = 0;
        for index in 0..table.count {
            let end = table.end(index);
            corrupt_unless(end >= previous && end <= names, "table names")?;
            corrupt_unless(
                index == 0 || table.name_bytes(index - 1) < table.name_bytes(index),
                "table order",
            )?;
            previous = end;
        }
        corrupt_unless(previous == names, "table names")?;
        corrupt_unless(
            std::str::from_utf8(&table.bytes[count * record..]).is_ok(),
            "table names",
        )?;
        Ok(table)
    }

    fn row(&self, index: u32) -> &[u8] {
        let start = index as usize * self.record;
        &self.bytes[start..start + self.record]
    }

    fn end(&self, index: u32) -> usize {
        u32_at(self.row(index), self.end_at) as usize
    }

    fn name_bytes(&self, index: u32) -> &[u8] {
        let names = self.count as usize * self.record;
        let start = index.checked_sub(1).map_or(0, |index| self.end(index));
        &self.bytes[names + start..names + self.end(index)]
    }

    fn name(&self, index: u32) -> &str {
        std::str::from_utf8(self.name_bytes(index)).unwrap_or_default()
    }

    fn find(&self, name: &[u8]) -> std::result::Result<u32, u32> {
        let index = partition(self.count, |index| self.name_bytes(index) < name);
        if index < self.count && self.name_bytes(index) == name {
            Ok(index)
        } else {
            Err(index)
        }
    }

    fn under(&self, dir: &str) -> Range<u32> {
        if dir.is_empty() {
            return 0..self.count;
        }
        let prefix = [dir.as_bytes(), b"/"].concat();
        let start = partition(self.count, |index| {
            self.name_bytes(index) < prefix.as_slice()
        });
        let end = partition(self.count, |index| {
            let name = self.name_bytes(index);
            name < prefix.as_slice() || name.starts_with(&prefix)
        });
        start..end
    }
}

fn partition(count: u32, before: impl Fn(u32) -> bool) -> u32 {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = low + (high - low) / 2;
        if before(middle) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

#[inline]
fn u32_at(bytes: &[u8], at: usize) -> u32 {
    bytes
        .get(at..at + 4)
        .and_then(|part| part.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

#[cfg(unix)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buffer, offset)
}

#[cfg(windows)]
fn read_at(file: &File, mut buffer: &mut [u8], mut offset: u64) -> std::io::Result<()> {
    while !buffer.is_empty() {
        let read = std::os::windows::fs::FileExt::seek_read(file, buffer, offset)?;
        if read == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        buffer = &mut buffer[read..];
        offset += read as u64;
    }
    Ok(())
}
