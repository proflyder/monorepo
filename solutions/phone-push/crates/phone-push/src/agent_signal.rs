use serde::Deserialize;

const NODE_ID_CHARS: usize = 32;
const IDENTIFIER_CHARS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Finished,
    Failed,
    NeedsApproval,
    NeedsAnswer,
    Resolved,
}

impl Kind {
    #[must_use]
    pub const fn wire(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Failed => "failed",
            Self::NeedsApproval => "needs_approval",
            Self::NeedsAnswer => "needs_answer",
            Self::Resolved => "resolved",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSignal {
    pub signal_id: String,
    pub kind: Kind,
    pub node_id: String,
    #[serde(rename = "ref")]
    pub reference: String,
    pub occurred_at_unix_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid signal")]
pub struct InvalidSignal;

impl AgentSignal {
    pub fn parse(body: &[u8]) -> Result<Self, InvalidSignal> {
        let signal: Self = serde_json::from_slice(body).map_err(|_| InvalidSignal)?;
        let valid = is_identifier(&signal.signal_id)
            && is_identifier(&signal.reference)
            && is_node_id(&signal.node_id)
            && signal.occurred_at_unix_ms > 0;
        valid.then_some(signal).ok_or(InvalidSignal)
    }
}

fn is_identifier(text: &str) -> bool {
    text.len() == IDENTIFIER_CHARS
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_node_id(text: &str) -> bool {
    text.len() == NODE_ID_CHARS
        && text
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'2'..=b'7'))
}

#[cfg(test)]
mod tests {
    use rand::rngs::StdRng;
    use rand::{RngExt as _, SeedableRng as _};
    use serde_json::{Value, json};

    use super::*;

    fn valid() -> Value {
        json!({
            "signal_id": "0123456789abcdef".repeat(2),
            "kind": "needs_approval",
            "node_id": "abcdefghijklmnopqrstuvwxyz234567",
            "ref": "fedcba9876543210".repeat(2),
            "occurred_at_unix_ms": 1_767_225_600_000_i64,
        })
    }

    fn parse(value: &Value) -> Result<AgentSignal, InvalidSignal> {
        AgentSignal::parse(value.to_string().as_bytes())
    }

    #[test]
    fn every_kind_keeps_its_wire_name() {
        for kind in [
            "finished",
            "failed",
            "needs_approval",
            "needs_answer",
            "resolved",
        ] {
            let mut signal = valid();
            signal["kind"] = json!(kind);
            assert_eq!(parse(&signal).expect("signal").kind.wire(), kind);
        }
    }

    #[test]
    fn a_missing_or_damaged_field_is_refused() {
        let fields = ["signal_id", "kind", "node_id", "ref", "occurred_at_unix_ms"];
        for field in fields {
            let mut signal = valid();
            signal.as_object_mut().expect("object").remove(field);
            assert_eq!(parse(&signal), Err(InvalidSignal), "{field}");
        }
        for (field, value) in [
            ("signal_id", json!("0".repeat(31))),
            ("signal_id", json!("A".repeat(32))),
            ("kind", json!("shutdown")),
            ("kind", json!("unspecified")),
            ("node_id", json!("a".repeat(33))),
            ("node_id", json!("a1".repeat(16))),
            ("node_id", json!("\u{e9}".repeat(16))),
            ("ref", json!("a title that must not get through")),
            ("ref", json!(7)),
            ("occurred_at_unix_ms", json!(0)),
            ("occurred_at_unix_ms", json!(-1)),
            ("occurred_at_unix_ms", json!(1.5)),
            ("occurred_at_unix_ms", json!("1767225600000")),
        ] {
            let mut signal = valid();
            signal[field] = value.clone();
            assert_eq!(parse(&signal), Err(InvalidSignal), "{field} {value}");
        }
    }

    #[test]
    fn text_has_no_field_to_travel_in() {
        for field in ["title", "text", "project", "body"] {
            let mut signal = valid();
            signal[field] = json!("private");
            assert_eq!(parse(&signal), Err(InvalidSignal), "{field}");
        }
        let repeated = valid().to_string().replacen('{', r#"{"kind":"failed","#, 1);
        assert_eq!(AgentSignal::parse(repeated.as_bytes()), Err(InvalidSignal));
    }

    #[test]
    fn a_mutated_body_is_refused_or_still_well_formed() {
        let mut random = StdRng::seed_from_u64(7);
        let original = valid().to_string().into_bytes();
        for _ in 0..20_000 {
            let mut body = original.clone();
            for _ in 0..random.random_range(1..4) {
                let place = random.random_range(0..body.len());
                body[place] = random.random();
            }
            body.truncate(random.random_range(0..=body.len() * 2).min(body.len()));
            if let Ok(signal) = AgentSignal::parse(&body) {
                assert!(is_identifier(&signal.signal_id) && is_identifier(&signal.reference));
                assert!(is_node_id(&signal.node_id) && signal.occurred_at_unix_ms > 0);
            }
        }
    }
}
