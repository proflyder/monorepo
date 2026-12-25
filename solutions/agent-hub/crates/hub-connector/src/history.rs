use std::fmt;

use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{AuditAction, DenyCode, HistoryEntry, ListHistory};
use hub_protocol::contract::MAX_HISTORY_PAGE;
use hub_protocol::key::{AppId, ClientId};
use hub_transport::ByteStream;
use jiff::Timestamp;

use crate::duration::show_seconds;
use crate::enrolment::is_name;
use crate::session::{CallError, Session};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryLine {
    pub sequence: u64,
    pub at: Timestamp,
    pub client: Option<String>,
    pub target: Option<ClientId>,
    pub app: Option<AppId>,
    pub action: AuditAction,
    pub refusal: Option<DenyCode>,
    pub duration_s: u32,
}

pub async fn history<S: ByteStream>(
    session: &mut Session<S>,
    before_sequence: u64,
) -> Result<Vec<HistoryLine>, CallError> {
    let request = ListHistory {
        before_sequence,
        page_size: MAX_HISTORY_PAGE,
        ..ListHistory::default()
    };
    let Response::History(page) = session.call(request).await? else {
        return Err(CallError::Protocol);
    };
    if page.entries.len() > usize::try_from(MAX_HISTORY_PAGE).unwrap_or(usize::MAX) {
        return Err(CallError::Protocol);
    }
    page.entries
        .into_iter()
        .map(|entry| line(entry).ok_or(CallError::Protocol))
        .collect()
}

fn line(entry: HistoryEntry) -> Option<HistoryLine> {
    let HistoryEntry {
        client_name,
        target_client_id: target,
        app_id: app,
        ..
    } = entry;
    let client = (!client_name.is_empty()).then_some(client_name);
    if client.as_deref().is_some_and(|name| !is_name(name)) {
        return None;
    }
    let target = match target.as_str() {
        "" => None,
        id => Some(ClientId::parse(id).ok()?),
    };
    let app = match app.as_str() {
        "" => None,
        id => Some(AppId::parse(id).ok()?),
    };
    Some(HistoryLine {
        sequence: entry.sequence,
        at: Timestamp::from_millisecond(entry.at_unix_ms).ok()?,
        client,
        target,
        app,
        action: entry.action.as_known().unwrap_or_default(),
        refusal: (!entry.allowed).then(|| entry.deny_code.as_known().unwrap_or_default()),
        duration_s: entry.duration_s,
    })
}

const fn action_text(action: AuditAction) -> &'static str {
    match action {
        AuditAction::AUDIT_ACTION_ENROL => "enrolled",
        AuditAction::AUDIT_ACTION_OPEN_GRANT => "opened access",
        AuditAction::AUDIT_ACTION_RENEW_GRANT => "extended access",
        AuditAction::AUDIT_ACTION_CLOSE_GRANT => "closed access",
        AuditAction::AUDIT_ACTION_EXPIRE_GRANT => "access expired",
        AuditAction::AUDIT_ACTION_REVOKE_CLIENT => "removed a client",
        AuditAction::AUDIT_ACTION_LOCK => "locked the node",
        AuditAction::AUDIT_ACTION_UNLOCK => "unlocked the node",
        AuditAction::AUDIT_ACTION_OPEN_APP => "connected",
        AuditAction::AUDIT_ACTION_TASK => "sent a task request",
        AuditAction::AUDIT_ACTION_REPLACE_APPROVAL_KEY => "replaced the approval key",
        AuditAction::AUDIT_ACTION_UNSPECIFIED => "did something this version does not know",
    }
}

impl fmt::Display for HistoryLine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let client = self.client.as_deref().unwrap_or("on the node");
        let action = action_text(self.action);
        write!(
            formatter,
            "{} {:.0} {client}: {action}",
            self.sequence, self.at
        )?;
        if let Some(app) = &self.app {
            write!(formatter, ", {app}")?;
        }
        if let Some(target) = &self.target {
            write!(formatter, ", for {target}")?;
        }
        if self.duration_s > 0 {
            write!(formatter, ", {}", show_seconds(self.duration_s))?;
        }
        self.refusal.map_or(Ok(()), |code| {
            write!(formatter, ", refused: {}", CallError::Denied(code))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> HistoryEntry {
        HistoryEntry {
            sequence: 7,
            at_unix_ms: 1_767_225_600_500,
            client_name: "phone".to_owned(),
            target_client_id: "b".repeat(32),
            app_id: "terminal".to_owned(),
            action: AuditAction::AUDIT_ACTION_OPEN_GRANT.into(),
            allowed: true,
            duration_s: 3600,
            ..HistoryEntry::default()
        }
    }

    #[test]
    fn a_line_names_who_acted_and_for_whom() {
        let shown = line(entry()).expect("line").to_string();
        let expected = format!(
            "7 2026-01-01T00:00:00Z phone: opened access, terminal, for {}, 1 h",
            "b".repeat(32)
        );
        assert_eq!(shown, expected);
        let refused = HistoryEntry {
            target_client_id: String::new(),
            deny_code: DenyCode::DENY_CODE_LOCKED.into(),
            allowed: false,
            ..entry()
        };
        let shown = line(refused).expect("line").to_string();
        assert!(!shown.contains(", for ") && shown.contains("refused: the node is locked"));
    }

    #[test]
    fn values_that_could_forge_a_line_are_refused() {
        for wrong in [
            HistoryEntry {
                client_name: "a\nb".to_owned(),
                ..entry()
            },
            HistoryEntry {
                target_client_id: "x\n".to_owned(),
                ..entry()
            },
            HistoryEntry {
                app_id: "a b".to_owned(),
                ..entry()
            },
            HistoryEntry {
                at_unix_ms: i64::MAX,
                ..entry()
            },
        ] {
            assert_eq!(line(wrong), None);
        }
    }
}
