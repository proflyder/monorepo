use xxhash_rust::xxh3::xxh3_64;

use crate::error::{Error, Result};
use crate::text::{self, Code};

pub const FORMAT_VERSION: u32 = 3;
pub(super) const PAGE_BYTES: usize = 16 * 1024;
pub(super) const MAGIC: [u8; 8] = *b"CODEIDX\0";
pub(super) const DICT_BLOCK: usize = 32;
pub(super) const FILE_RECORD: usize = 48;
pub(super) const DIR_RECORD: usize = 36;
pub(super) const TERM_RECORD: usize = 16;

pub(super) const SECTIONS: usize = 7;
const FIELDS: usize = 6;
pub const HEADER_BYTES: usize = 8 + 8 + FIELDS * 8 + (SECTIONS + 1) * 16 + 8 + 8;

#[derive(Debug, Clone, Copy)]
pub(super) enum Section {
    Rules,
    Dirs,
    Files,
    Lengths,
    Postings,
    TermIndex,
    Terms,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) offset: u64,
    pub(super) length: u64,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Header {
    pub(super) rules_hash: u64,
    pub(super) files: u32,
    pub(super) dirs: u32,
    pub(super) chunks: u32,
    pub(super) term_blocks: u32,
    pub(super) total_length: u64,
    pub(super) sections: [Span; SECTIONS],
    pub(super) checksums: Span,
    pub(super) checksums_hash: u64,
}

impl Header {
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_BYTES);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&text::VERSION.to_le_bytes());
        let mut fields = vec![
            self.rules_hash,
            self.files.into(),
            self.dirs.into(),
            self.chunks.into(),
            self.term_blocks.into(),
            self.total_length,
        ];
        for span in self.sections.iter().chain([&self.checksums]) {
            fields.extend([span.offset, span.length]);
        }
        fields.push(self.checksums_hash);
        out.extend(fields.iter().flat_map(|field| field.to_le_bytes()));
        out.extend_from_slice(&xxh3_64(&out).to_le_bytes());
        out
    }

    pub(super) fn decode(bytes: &[u8], file_length: u64) -> Result<Self> {
        let mut input = Reader::new(bytes);
        if input.take(8)? != MAGIC {
            return Err(Error::Corrupt("signature"));
        }
        let (format, words) = (input.u32()?, input.u32()?);
        if (format, words) != (FORMAT_VERSION, text::VERSION) {
            return Err(Error::Version {
                format,
                text: words,
                expected_format: FORMAT_VERSION,
                expected_text: text::VERSION,
            });
        }
        let body = bytes.len().saturating_sub(8);
        if Reader::new(&bytes[body..]).u64()? != xxh3_64(&bytes[..body]) {
            return Err(Error::Corrupt("header checksum"));
        }
        let mut header = Self {
            rules_hash: input.u64()?,
            files: input.count()?,
            dirs: input.count()?,
            chunks: input.count()?,
            term_blocks: input.count()?,
            total_length: input.u64()?,
            ..Self::default()
        };
        for span in header.sections.iter_mut().chain([&mut header.checksums]) {
            *span = Span {
                offset: input.u64()?,
                length: input.u64()?,
            };
            let end = span.offset.checked_add(span.length);
            if end.is_none_or(|end| end > file_length) {
                return Err(Error::Corrupt("section bounds"));
            }
        }
        header.checksums_hash = input.u64()?;
        Ok(header)
    }

    pub(super) const fn span(&self, section: Section) -> Span {
        self.sections[section as usize]
    }

    pub(super) fn first_page(&self, section: Section) -> usize {
        self.sections[..section as usize]
            .iter()
            .map(|span| pages(span.length))
            .sum()
    }
}

pub(super) const fn pages(length: u64) -> usize {
    length.div_ceil(PAGE_BYTES as u64) as usize
}

pub(super) struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(super) const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    pub(super) const fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub(super) const fn remaining(&self) -> usize {
        self.bytes.len()
    }

    pub(super) fn take(&mut self, length: usize) -> Result<&'a [u8]> {
        let (head, tail) = self
            .bytes
            .split_at_checked(length)
            .ok_or(Error::Corrupt("unexpected end"))?;
        self.bytes = tail;
        Ok(head)
    }

    pub(super) fn u32(&mut self) -> Result<u32> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub(super) fn u64(&mut self) -> Result<u64> {
        Ok(u64::from(self.u32()?) | (u64::from(self.u32()?) << 32))
    }

    fn count(&mut self) -> Result<u32> {
        u32::try_from(self.u64()?).map_err(|_| Error::Corrupt("counter"))
    }

    #[inline]
    pub(super) fn varint(&mut self) -> Result<u32> {
        if let Some((&byte, tail)) = self.bytes.split_first()
            && byte < 0x80
        {
            self.bytes = tail;
            return Ok(byte.into());
        }
        self.long_varint()
    }

    fn long_varint(&mut self) -> Result<u32> {
        let mut value = 0_u64;
        for shift in (0..35).step_by(7) {
            let byte = self.take(1)?[0];
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return u32::try_from(value).map_err(|_| Error::Corrupt("number"));
            }
        }
        Err(Error::Corrupt("number"))
    }

    pub(super) fn name(&mut self, name: &mut Vec<u8>) -> Result<()> {
        let head = self.take(2)?;
        corrupt_unless(usize::from(head[0]) <= name.len(), "dictionary")?;
        name.truncate(head[0].into());
        name.extend_from_slice(self.take(head[1].into())?);
        Ok(())
    }

    pub(super) fn string(&mut self) -> Result<&'a str> {
        let length = self.varint()? as usize;
        std::str::from_utf8(self.take(length)?).map_err(|_| Error::Corrupt("text"))
    }
}

pub(super) fn put_varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

pub(super) fn put_string(out: &mut Vec<u8>, value: &str) {
    put_varint(out, value.len() as u32);
    out.extend_from_slice(value.as_bytes());
}

pub(super) fn put_name(out: &mut Vec<u8>, previous: &[u8], name: &[u8]) {
    let shared = previous
        .iter()
        .zip(name)
        .take_while(|(a, b)| a == b)
        .count();
    out.extend_from_slice(&[shared as u8, (name.len() - shared) as u8]);
    out.extend_from_slice(&name[shared..]);
}

pub(super) fn put_posting(out: &mut Vec<u8>, gap: u32, code: Code) {
    put_varint(out, (gap << 1) | u32::from(code == Code::ONCE));
    if code != Code::ONCE {
        put_varint(out, code.bits());
    }
}

pub(super) fn corrupt_unless(condition: bool, what: &'static str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::Corrupt(what))
    }
}

#[cfg(test)]
pub fn reseal(bytes: &mut [u8]) {
    let Ok(mut header) = Header::decode(&bytes[..HEADER_BYTES], bytes.len() as u64) else {
        return;
    };
    let mut hashes = Vec::new();
    for span in header.sections {
        let section = &bytes[span.offset as usize..(span.offset + span.length) as usize];
        hashes.extend(
            section
                .chunks(PAGE_BYTES)
                .flat_map(|page| xxh3_64(page).to_le_bytes()),
        );
    }
    let start = header.checksums.offset as usize;
    bytes[start..start + hashes.len()].copy_from_slice(&hashes);
    header.checksums_hash = xxh3_64(&hashes);
    bytes[..HEADER_BYTES].copy_from_slice(&header.encode());
}
