use hub_protocol::common::SignalKind;

#[must_use]
pub fn signal_kind(event: &str, detail: &str) -> Option<SignalKind> {
    match (event, detail) {
        ("thread.run_settled", "completed") => Some(SignalKind::SIGNAL_KIND_FINISHED),
        ("thread.run_settled", "failed") => Some(SignalKind::SIGNAL_KIND_FAILED),
        ("thread.needs_input", "approval") => Some(SignalKind::SIGNAL_KIND_NEEDS_APPROVAL),
        ("thread.needs_input", "user_input") => Some(SignalKind::SIGNAL_KIND_NEEDS_ANSWER),
        ("thread.input_resolved", _) => Some(SignalKind::SIGNAL_KIND_RESOLVED),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_known_events_become_signals() {
        assert_eq!(
            signal_kind("thread.run_settled", "completed"),
            Some(SignalKind::SIGNAL_KIND_FINISHED)
        );
        assert_eq!(
            signal_kind("thread.needs_input", "user_input"),
            Some(SignalKind::SIGNAL_KIND_NEEDS_ANSWER)
        );
        assert_eq!(signal_kind("thread.run_settled", "cancelled"), None);
        assert_eq!(signal_kind("pull_request.opened", ""), None);
    }
}
