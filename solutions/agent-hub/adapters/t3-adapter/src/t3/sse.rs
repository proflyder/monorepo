#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("an event is larger than the limit")]
pub struct SseError;

#[derive(Debug)]
pub struct SseParser {
    limit: usize,
    line: Vec<u8>,
    data: Vec<u8>,
    has_data: bool,
    after_return: bool,
}

impl SseParser {
    #[must_use]
    pub const fn new(limit: usize) -> Self {
        Self {
            limit,
            line: Vec::new(),
            data: Vec::new(),
            has_data: false,
            after_return: false,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, SseError> {
        let mut events = Vec::new();
        for &byte in bytes {
            let continues_return = self.after_return && byte == b'\n';
            self.after_return = byte == b'\r';
            if continues_return {
                continue;
            }
            if matches!(byte, b'\n' | b'\r') {
                events.extend(self.end_line());
                continue;
            }
            if self.line.len() + self.data.len() >= self.limit {
                return Err(SseError);
            }
            self.line.push(byte);
        }
        Ok(events)
    }

    fn end_line(&mut self) -> Option<Vec<u8>> {
        let line = std::mem::take(&mut self.line);
        if line.is_empty() {
            let has_data = std::mem::take(&mut self.has_data);
            let data = std::mem::take(&mut self.data);
            return has_data.then_some(data);
        }
        let value = line.strip_prefix(b"data")?;
        let value = match value {
            [] => value,
            [b':', b' ', rest @ ..] | [b':', rest @ ..] => rest,
            _ => return None,
        };
        if self.has_data {
            self.data.push(b'\n');
        }
        self.has_data = true;
        self.data.extend_from_slice(value);
        None
    }
}

#[cfg(test)]
mod tests {
    use rand::rngs::StdRng;
    use rand::{RngExt as _, SeedableRng as _};

    use super::*;

    const SAMPLE: &[u8] =
        b": note\r\nevent: message\r\ndata: one\r\n\r\ndata:two\ndata: three\n\nid: 7\n\ndata\n\n";

    fn whole(input: &[u8]) -> Vec<Vec<u8>> {
        SseParser::new(1024).push(input).expect("events")
    }

    #[test]
    fn fields_and_line_ends_follow_the_standard() {
        assert_eq!(
            whole(SAMPLE),
            [b"one".to_vec(), b"two\nthree".to_vec(), Vec::new()]
        );
        assert_eq!(whole(b"data: a\r\rdata: b\r\r"), [b"a", b"b"]);
        assert!(whole(b"database: a\n\n").is_empty());
        assert!(whole(b"data: unfinished\n").is_empty());
    }

    #[test]
    fn any_split_of_the_input_gives_the_same_events() {
        let expected = whole(SAMPLE);
        let mut random = StdRng::seed_from_u64(1);
        for _ in 0..2_000 {
            let mut parser = SseParser::new(1024);
            let mut events = Vec::new();
            let mut rest = SAMPLE;
            while !rest.is_empty() {
                let (part, tail) = rest.split_at(random.random_range(1..=rest.len()));
                events.extend(parser.push(part).expect("part"));
                rest = tail;
            }
            assert_eq!(events, expected);
        }
    }

    #[test]
    fn random_input_neither_panics_nor_grows_past_the_limit() {
        const ALPHABET: &[u8] = b"data: \r\n\0x\xff";
        let mut random = StdRng::seed_from_u64(2);
        for _ in 0..5_000 {
            let mut parser = SseParser::new(32);
            for _ in 0..random.random_range(0..200) {
                let byte = ALPHABET[random.random_range(0..ALPHABET.len())];
                if parser.push(&[byte]).is_err() {
                    break;
                }
                assert!(parser.line.len() + parser.data.len() <= 2 * 32);
            }
        }
    }

    #[test]
    fn an_endless_event_is_refused() {
        let mut parser = SseParser::new(16);
        assert_eq!(parser.push(&[b'x'; 17]), Err(SseError));
        let mut parser = SseParser::new(16);
        assert_eq!(parser.push(&b"data: a\n".repeat(20)), Err(SseError));
    }
}
