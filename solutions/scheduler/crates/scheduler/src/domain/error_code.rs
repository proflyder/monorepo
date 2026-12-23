use std::fmt;

use crate::domain::validation::ErrorKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorCode {
    IdRequired,
    EventIdRequired,
    LabelRequired,
    DurationNotPositive,
    NotRinging,
    NotLeased,
    LeaseExpired,
    IdempotencyKeyExists,
    IdempotencyKeyReused,
    IdempotentTimerMissing,
    IdempotentScheduleMissing,
    NoUpcomingOccurrence,
    UnsupportedScheduleKind,
    ReminderRepeat,
    TaskRepeat,
    TaskFields,
    TaskKindFixed,
    InvalidJson,
    ScenarioNotSerializable,
    EmptyDedupeKey,
    LimitRange,
    SnoozeRange,
    LeasedByOther,
    TaskCancelOnly,
    TaskLeased,
    LabelTooLong(usize),
    IdempotencyKeyTooLong(usize),
    PayloadTooLarge(usize),
    DetailTooLong(usize),
    DurationTooLong(String),
    RunAtTooFar(String),
    TimerLimit(i64),
    ScenarioManaged(String),
    TimerNotActive(String),
    InvalidScheduleRule(String),
}

impl ErrorCode {
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::NotRinging
            | Self::NotLeased
            | Self::LeaseExpired
            | Self::NoUpcomingOccurrence
            | Self::LeasedByOther
            | Self::TaskLeased
            | Self::TaskCancelOnly
            | Self::ScenarioManaged(_)
            | Self::TimerNotActive(_) => ErrorKind::Precondition,
            Self::IdempotencyKeyExists
            | Self::IdempotencyKeyReused
            | Self::IdempotentTimerMissing
            | Self::IdempotentScheduleMissing => ErrorKind::Idempotency,
            Self::TimerLimit(_) => ErrorKind::LimitExceeded,
            _ => ErrorKind::InvalidArgument,
        }
    }

    #[must_use]
    pub const fn key(&self) -> &'static str {
        match self {
            Self::IdRequired => "scheduler.error.id_required",
            Self::EventIdRequired => "scheduler.error.event_id_required",
            Self::LabelRequired => "scheduler.error.label_required",
            Self::DurationNotPositive => "scheduler.error.duration_positive",
            Self::NotRinging => "scheduler.error.schedule_not_ringing",
            Self::NotLeased => "scheduler.error.event_not_leased",
            Self::LeaseExpired => "scheduler.error.lease_expired",
            Self::IdempotencyKeyExists => "scheduler.error.idempotency_key_exists",
            Self::IdempotencyKeyReused => "scheduler.error.idempotency_key_reused",
            Self::IdempotentTimerMissing => "scheduler.error.idempotent_timer_missing",
            Self::IdempotentScheduleMissing => "scheduler.error.idempotent_schedule_missing",
            Self::NoUpcomingOccurrence => "scheduler.error.no_upcoming_occurrence",
            Self::UnsupportedScheduleKind => "scheduler.error.unsupported_schedule_kind",
            Self::ReminderRepeat => "scheduler.error.reminder_repeat",
            Self::TaskRepeat => "scheduler.error.task_repeat",
            Self::TaskFields => "scheduler.error.task_fields",
            Self::TaskKindFixed => "scheduler.error.task_kind_fixed",
            Self::InvalidJson => "scheduler.error.invalid_json",
            Self::ScenarioNotSerializable => "scheduler.error.scenario_not_serializable",
            Self::EmptyDedupeKey => "scheduler.error.empty_dedupe_key",
            Self::LimitRange => "scheduler.error.limit_range",
            Self::SnoozeRange => "scheduler.error.snooze_range",
            Self::LeasedByOther => "scheduler.error.event_leased_by_other",
            Self::TaskCancelOnly => "scheduler.error.task_cancel_only",
            Self::TaskLeased => "scheduler.error.task_leased",
            Self::LabelTooLong(_) => "scheduler.error.label_too_long",
            Self::IdempotencyKeyTooLong(_) => "scheduler.error.idempotency_key_too_long",
            Self::PayloadTooLarge(_) => "scheduler.error.payload_too_large",
            Self::DetailTooLong(_) => "scheduler.error.detail_too_long",
            Self::DurationTooLong(_) => "scheduler.error.duration_too_long",
            Self::RunAtTooFar(_) => "scheduler.error.run_at_too_far",
            Self::TimerLimit(_) => "scheduler.error.timer_limit",
            Self::ScenarioManaged(_) => "scheduler.error.scenario_managed",
            Self::TimerNotActive(_) => "scheduler.error.timer_not_active",
            Self::InvalidScheduleRule(_) => "scheduler.error.invalid_schedule_rule",
        }
    }

    #[must_use]
    pub fn argument(&self) -> Option<(&'static str, String)> {
        match self {
            Self::LabelTooLong(value)
            | Self::IdempotencyKeyTooLong(value)
            | Self::PayloadTooLarge(value)
            | Self::DetailTooLong(value) => Some(("limit", value.to_string())),
            Self::DurationTooLong(value) | Self::RunAtTooFar(value) => {
                Some(("limit", value.clone()))
            }
            Self::TimerLimit(value) => Some(("limit", value.to_string())),
            Self::ScenarioManaged(value) => Some(("scenario", value.to_string())),
            Self::TimerNotActive(value) => Some(("state", value.to_string())),
            _ => None,
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::LabelTooLong(value) => return write!(formatter, "label exceeds {value} bytes"),
            Self::IdempotencyKeyTooLong(value) => {
                return write!(formatter, "idempotency key exceeds {value} bytes");
            }
            Self::PayloadTooLarge(value) => {
                return write!(formatter, "payload exceeds {value} bytes");
            }
            Self::DetailTooLong(value) => return write!(formatter, "detail exceeds {value} bytes"),
            Self::DurationTooLong(value) => return write!(formatter, "duration exceeds {value}"),
            Self::RunAtTooFar(value) => {
                return write!(formatter, "run_at_unix is more than {value} ahead");
            }
            Self::TimerLimit(value) => return write!(formatter, "at most {value} active timers"),
            Self::ScenarioManaged(value) => {
                return write!(formatter, "managed by scenario {value}");
            }
            Self::TimerNotActive(value) => return write!(formatter, "timer is {value}"),
            Self::InvalidScheduleRule(value) => return formatter.write_str(value),
            Self::IdRequired => "id is required",
            Self::EventIdRequired => "event_id is required",
            Self::LabelRequired => "label is required",
            Self::DurationNotPositive => "duration_seconds must be positive",
            Self::NotRinging => "schedule is not ringing",
            Self::NotLeased => "event is not leased",
            Self::LeaseExpired => "lease has expired",
            Self::IdempotencyKeyExists => "idempotency key already exists",
            Self::IdempotencyKeyReused => "idempotency key reused with a different request",
            Self::IdempotentTimerMissing => "idempotent timer no longer exists",
            Self::IdempotentScheduleMissing => "idempotent schedule no longer exists",
            Self::NoUpcomingOccurrence => "schedule has no upcoming occurrence",
            Self::UnsupportedScheduleKind => "unsupported schedule kind",
            Self::ReminderRepeat => "reminders must use REPEAT_KIND_ONCE",
            Self::TaskRepeat => "task schedules must recur; use EnqueueTask for a single run",
            Self::TaskFields => "task_type and queue are only valid for SCHEDULE_KIND_TASK",
            Self::TaskKindFixed => "schedule kind cannot change to or from SCHEDULE_KIND_TASK",
            Self::InvalidJson => "payload_json must be valid JSON",
            Self::ScenarioNotSerializable => "scenario body is not serializable",
            Self::EmptyDedupeKey => "empty dedupe key",
            Self::LimitRange => "limit must be 1..200",
            Self::SnoozeRange => "snooze minutes must be 0..1440",
            Self::LeasedByOther => "event is leased by another consumer",
            Self::TaskCancelOnly => "only task events can be cancelled; use StopSchedule",
            Self::TaskLeased => "task is already leased by an executor",
        };
        formatter.write_str(text)
    }
}
