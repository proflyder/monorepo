use crate::domain::event::SourceKind;
use crate::domain::hash::canonical_schedule;
use crate::domain::occurrence::{Occurrence, RingWindow};
use crate::domain::rule::{Repeat, Rule, WallTime};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ScheduleKind {
    #[default]
    Unspecified = 0,
    Alarm = 1,
    Reminder = 2,
    Scenario = 3,
    Task = 4,
}

impl ScheduleKind {
    #[must_use]
    pub const fn code(self) -> i32 {
        self as i32
    }

    #[must_use]
    pub const fn from_code(code: i32) -> Option<Self> {
        match code {
            0 => Some(Self::Unspecified),
            1 => Some(Self::Alarm),
            2 => Some(Self::Reminder),
            3 => Some(Self::Scenario),
            4 => Some(Self::Task),
            _ => None,
        }
    }

    #[must_use]
    pub const fn source_kind(self) -> SourceKind {
        match self {
            Self::Alarm => SourceKind::Alarm,
            Self::Reminder => SourceKind::Reminder,
            Self::Scenario => SourceKind::Scenario,
            Self::Task => SourceKind::Task,
            Self::Unspecified => SourceKind::Unspecified,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Schedule {
    pub id: String,
    pub label: String,
    pub kind: ScheduleKind,
    pub at: WallTime,
    pub once_unix: i64,
    pub repeat: Repeat,
    pub weekdays: Vec<i32>,
    pub next_due_unix: i64,
    pub enabled: bool,
    pub payload_json: String,
    pub revision: i64,
    pub created_unix: i64,
    pub updated_unix: i64,
    pub deleted_unix: i64,
    pub last_fired_unix: i64,
    pub snooze_until_unix: i64,
    pub snooze_count: i64,
    pub active_occurrence_unix: i64,
    pub active_until_unix: i64,
    pub task_type: String,
    pub queue: String,
}

impl Schedule {
    #[must_use]
    pub fn rule(&self) -> Rule {
        Rule {
            at: self.at,
            repeat: self.repeat,
            weekdays: self.weekdays.clone(),
            once_unix: self.once_unix,
        }
    }

    #[must_use]
    pub const fn ring_window(&self) -> RingWindow {
        RingWindow {
            active_occurrence_unix: self.active_occurrence_unix,
            active_until_unix: self.active_until_unix,
            snooze_until_unix: self.snooze_until_unix,
        }
    }

    #[must_use]
    pub fn active_occurrence(&self, now_unix: i64) -> Option<Occurrence> {
        self.ring_window().active_occurrence(now_unix)
    }

    #[must_use]
    pub fn occurrence_to_close(&self, now_unix: i64) -> Option<Occurrence> {
        self.ring_window().occurrence_to_close(now_unix)
    }

    #[must_use]
    pub fn canonical(&self) -> String {
        let canonical = canonical_schedule(
            &self.label,
            self.kind,
            self.once_unix,
            self.at,
            self.repeat,
            &self.weekdays,
            self.enabled,
            &self.payload_json,
        );
        if self.kind == ScheduleKind::Task {
            format!("{canonical}|{}|{}", self.task_type, self.queue)
        } else {
            canonical
        }
    }
}
