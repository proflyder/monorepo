use home_proto::{localized, localized_with, v1::LocalizedText};

use crate::domain::{DomainError, ErrorKind};
use crate::store::StoreError;

pub fn connect(error: connectrpc::ConnectError, key: &str) -> connectrpc::ConnectError {
    error.with_detail(home_proto::error_detail(&localized(key)))
}

fn kind_key(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::InvalidArgument => "scheduler.error.invalid_argument",
        ErrorKind::NotFound => "scheduler.error.not_found",
        ErrorKind::Conflict => "scheduler.error.revision_conflict",
        ErrorKind::Idempotency => "scheduler.error.idempotency_conflict",
        ErrorKind::Precondition => "scheduler.error.precondition",
        ErrorKind::LimitExceeded => "scheduler.error.limit_exceeded",
        ErrorKind::ConsumerDenied => "scheduler.error.consumer_denied",
    }
}

pub fn domain_error(error: &DomainError) -> connectrpc::ConnectError {
    let text = error_text(&StoreError::Domain(error.clone()));
    connectrpc::ConnectError::invalid_argument(error.to_string())
        .with_detail(home_proto::error_detail(&text))
}

#[must_use]
pub fn error_text(error: &StoreError) -> LocalizedText {
    match error {
        StoreError::NotFound => localized("scheduler.error.not_found"),
        StoreError::ConsumerDenied => localized("scheduler.error.consumer_denied"),
        StoreError::Sqlite(_) => localized("scheduler.error.internal"),
        StoreError::Domain(domain) => {
            let Some(code) = domain.code() else {
                return localized(kind_key(domain.kind()));
            };
            match code.argument() {
                Some((name, value)) => localized_with(code.key(), [(name, value)]),
                None => localized(code.key()),
            }
        }
    }
}

#[must_use]
pub fn event_detail_text(detail: &str) -> LocalizedText {
    match detail {
        "deleted" => localized("scheduler.event.deleted"),
        "stopped" => localized("scheduler.event.stopped"),
        "skipped" => localized("scheduler.event.skipped"),
        "snoozed" => localized("scheduler.event.snoozed"),
        "cancelled" => localized("scheduler.event.cancelled"),
        "ring_window_expired" => localized("scheduler.event.ring_window_expired"),
        "rule_changed" => localized("scheduler.event.rule_changed"),
        _ => detail_with_args(detail),
    }
}

fn detail_with_args(detail: &str) -> LocalizedText {
    if let Some(value) = detail.strip_prefix("snoozed for ") {
        let minutes = value.strip_suffix(" minutes").unwrap_or(value);
        return localized_with(
            "scheduler.event.snoozed_for",
            [("minutes", minutes.to_owned())],
        );
    }
    if let Some(value) = detail.strip_prefix("missed_grace: ") {
        let seconds = value.strip_suffix(" seconds late").unwrap_or(value);
        return localized_with("scheduler.event.missed", [("seconds", seconds.to_owned())]);
    }
    localized("")
}

#[must_use]
pub fn tick_error_text(error: &str) -> LocalizedText {
    if error.trim().is_empty() {
        return localized("");
    }
    localized("scheduler.status.tick_failed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ErrorCode;

    #[test]
    fn error_codes_get_specific_keys_and_bounds_become_arguments() {
        let not_ringing = error_text(&StoreError::from(ErrorCode::NotRinging));
        assert_eq!(not_ringing.key, "scheduler.error.schedule_not_ringing");

        let too_long = error_text(&StoreError::from(ErrorCode::LabelTooLong(200)));
        assert_eq!(too_long.key, "scheduler.error.label_too_long");
        assert_eq!(too_long.args["limit"], "200");

        let timer_limit = StoreError::from(ErrorCode::TimerLimit(64));
        assert_eq!(
            timer_limit.to_string(),
            "limit exceeded: at most 64 active timers"
        );
        let text = error_text(&timer_limit);
        assert_eq!(text.key, "scheduler.error.timer_limit");
        assert_eq!(text.args["limit"], "64");
    }

    #[test]
    fn unknown_details_never_use_the_legacy_sentence() {
        let error = StoreError::Domain(DomainError::invalid("an internal-shaped detail"));
        assert_eq!(error_text(&error).key, "scheduler.error.invalid_argument");
        assert!(error_text(&error).args.is_empty());
        assert_eq!(
            error_text(&StoreError::Sqlite(home_sqlite::SqliteError::Panicked)).key,
            "scheduler.error.internal"
        );
    }

    #[test]
    fn event_details_are_keys_with_typed_arguments() {
        assert_eq!(event_detail_text("deleted").key, "scheduler.event.deleted");
        let snoozed = event_detail_text("snoozed for 9 minutes");
        assert_eq!(snoozed.key, "scheduler.event.snoozed_for");
        assert_eq!(snoozed.args["minutes"], "9");
        let missed = event_detail_text("missed_grace: 601 seconds late");
        assert_eq!(missed.key, "scheduler.event.missed");
        assert_eq!(missed.args["seconds"], "601");
        assert!(event_detail_text("executor said something").key.is_empty());
    }
}
