use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

const HEAD_BYTES: usize = 8;
const PART_BYTES: usize = 4;
const MAX_PARTS: usize = 15;
pub const MAX_BYTES: usize = HEAD_BYTES + MAX_PARTS * PART_BYTES;
const REVISION: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Sid([u8; MAX_BYTES]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotASid;

impl Display for NotASid {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str("not a security identifier")
    }
}

impl std::error::Error for NotASid {}

impl Sid {
    pub const LOCAL_SYSTEM: Self = Self::of_windows(&[18]);
    pub const ADMINISTRATORS: Self = Self::of_windows(&[32, 544]);

    const fn of_windows(parts: &[u32]) -> Self {
        let mut bytes = [0; MAX_BYTES];
        bytes[0] = REVISION;
        bytes[1] = parts.len() as u8;
        bytes[HEAD_BYTES - 1] = 5;
        let mut index = 0;
        while index < parts.len() {
            let part = parts[index].to_le_bytes();
            let start = HEAD_BYTES + index * PART_BYTES;
            bytes[start] = part[0];
            bytes[start + 1] = part[1];
            bytes[start + 2] = part[2];
            bytes[start + 3] = part[3];
            index += 1;
        }
        Self(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NotASid> {
        let parts = usize::from(*bytes.get(1).ok_or(NotASid)?);
        let expected = HEAD_BYTES + parts * PART_BYTES;
        if bytes[0] != REVISION || parts > MAX_PARTS || bytes.len() != expected {
            return Err(NotASid);
        }
        let mut own = [0; MAX_BYTES];
        own[..expected].copy_from_slice(bytes);
        Ok(Self(own))
    }

    fn authority(&self) -> u64 {
        self.0[2..HEAD_BYTES]
            .iter()
            .fold(0, |value, byte| value << 8 | u64::from(*byte))
    }

    fn parts(&self) -> impl Iterator<Item = u32> {
        self.0[HEAD_BYTES..]
            .as_chunks::<PART_BYTES>()
            .0
            .iter()
            .take(usize::from(self.0[1]))
            .map(|part| u32::from_le_bytes(*part))
    }
}

impl Display for Sid {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "S-{REVISION}-{}", self.authority())?;
        self.parts()
            .try_for_each(|part| write!(formatter, "-{part}"))
    }
}

impl fmt::Debug for Sid {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(self, formatter)
    }
}

impl FromStr for Sid {
    type Err = NotASid;

    fn from_str(text: &str) -> Result<Self, NotASid> {
        let mut words = text.strip_prefix("S-1-").ok_or(NotASid)?.split('-');
        let authority: u32 = number(words.next())?;
        let parts = words
            .map(|word| number(Some(word)))
            .collect::<Result<Vec<u32>, _>>()?;
        let count = u8::try_from(parts.len()).map_err(|_| NotASid)?;
        let mut bytes = vec![REVISION, count, 0, 0];
        bytes.extend(authority.to_be_bytes());
        bytes.extend(parts.into_iter().flat_map(u32::to_le_bytes));
        Self::from_bytes(&bytes)
    }
}

fn number(word: Option<&str>) -> Result<u32, NotASid> {
    word.filter(|word| word.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|word| word.parse().ok())
        .ok_or(NotASid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_bytes_name_the_same_account() {
        let bytes = [1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 2, 0, 0];
        let administrators = Sid::from_bytes(&bytes).expect("bytes");
        assert_eq!(administrators, Sid::ADMINISTRATORS);
        assert_eq!(administrators.to_string(), "S-1-5-32-544");
        for text in ["S-1-5-18", "S-1-1-0", "S-1-5-21-4294967295-2-3-1001"] {
            assert_eq!(text.parse::<Sid>().expect("text").to_string(), text);
        }
        assert_eq!("S-1-5-18".parse(), Ok(Sid::LOCAL_SYSTEM));
    }

    #[test]
    fn damaged_text_and_bytes_are_refused() {
        let long = format!("S-1-5{}", "-1".repeat(16));
        for text in [
            "",
            "S-1-",
            "S-2-5-18",
            "S-1-5-",
            "S-1-5-+1",
            "S-1-5-4294967296",
            &long,
        ] {
            assert_eq!(text.parse::<Sid>(), Err(NotASid), "{text}");
        }
        for bytes in [
            &[][..],
            &[1],
            &[1, 1, 0, 0, 0, 0, 0, 5],
            &[2, 0, 0, 0, 0, 0, 0, 5],
        ] {
            assert_eq!(Sid::from_bytes(bytes), Err(NotASid));
        }
    }
}
