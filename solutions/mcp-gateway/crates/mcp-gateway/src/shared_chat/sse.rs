#[derive(Debug, Default)]
pub struct SseParser {
    buffer: Vec<u8>,
}

impl SseParser {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<(String, String)> {
        self.buffer
            .extend(chunk.iter().filter(|byte| **byte != b'\r'));
        let mut events = Vec::new();
        while let Some(end) = self.buffer.windows(2).position(|pair| pair == b"\n\n") {
            let block: Vec<u8> = self.buffer.drain(..end + 2).collect();
            if let Some(event) = parse_block(&String::from_utf8_lossy(&block)) {
                events.push(event);
            }
        }
        events
    }
}

fn parse_block(block: &str) -> Option<(String, String)> {
    let mut name = String::from("message");
    let mut data = Vec::new();
    for line in block.lines() {
        if let Some(value) = line.strip_prefix("event:") {
            value.trim().clone_into(&mut name);
        }
        if let Some(value) = line.strip_prefix("data:") {
            data.push(value.strip_prefix(' ').unwrap_or(value));
        }
    }
    (!data.is_empty()).then(|| (name, data.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::SseParser;

    #[test]
    fn the_sse_parser_handles_split_frames() {
        let mut parser = SseParser::default();
        assert!(
            parser
                .push(b"event: assistant.delta\ndata: {\"del")
                .is_empty()
        );
        let events = parser.push(b"ta\":\"x\"}\n\n: keepalive\n\nevent: done\r\ndata: {}\r\n\r\n");
        assert_eq!(
            events,
            vec![
                ("assistant.delta".to_owned(), "{\"delta\":\"x\"}".to_owned()),
                ("done".to_owned(), "{}".to_owned())
            ]
        );
    }
}
