use hub_connector::session::CallError;
use hub_protocol::channel::DenyCode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    NodeAway,
    NoGrant,
    Locked,
    NotEnrolled,
    TargetNeeded,
    TargetUnknown,
    TaskUnknown,
    WaitsForOwner,
    Busy,
    Unavailable,
    TextSize,
    AgentChosenByNode,
    Refused,
    Protocol,
}

impl Failure {
    pub const ALL: [Self; 14] = [
        Self::NodeAway,
        Self::NoGrant,
        Self::Locked,
        Self::NotEnrolled,
        Self::TargetNeeded,
        Self::TargetUnknown,
        Self::TaskUnknown,
        Self::WaitsForOwner,
        Self::Busy,
        Self::Unavailable,
        Self::TextSize,
        Self::AgentChosenByNode,
        Self::Refused,
        Self::Protocol,
    ];

    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::NodeAway => "node_away",
            Self::NoGrant => "no_grant",
            Self::Locked => "node_locked",
            Self::NotEnrolled => "not_enrolled",
            Self::TargetNeeded => "target_needed",
            Self::TargetUnknown => "target_unknown",
            Self::TaskUnknown => "task_unknown",
            Self::WaitsForOwner => "waits_for_owner",
            Self::Busy => "busy",
            Self::Unavailable => "unavailable",
            Self::TextSize => "text_size",
            Self::AgentChosenByNode => "agent_chosen_by_node",
            Self::Refused => "refused",
            Self::Protocol => "protocol",
        }
    }

    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::NodeAway => "the node is not reachable",
            Self::NoGrant => "the owner has not opened tasks for this assistant on the node",
            Self::Locked => "the node is locked; the owner unlocks it on the node",
            Self::NotEnrolled => "this assistant is not enrolled at the node",
            Self::TargetNeeded => "project is required",
            Self::TargetUnknown => "the node offers no such project",
            Self::TaskUnknown => "the node knows no such task of this assistant",
            Self::WaitsForOwner => {
                "the task waits for the owner, who answers it on their own device"
            }
            Self::Busy => "the node has too many tasks or requests; try later",
            Self::Unavailable => {
                "the agent service of the node gave no answer; the request may still have arrived"
            }
            Self::TextSize => "the text is empty or longer than 12 KiB",
            Self::AgentChosenByNode => {
                "the node chooses provider, model, effort and machine; omit them"
            }
            Self::Refused => "the node refused the request",
            Self::Protocol => "the node gave an answer that does not fit the request",
        }
    }
}

impl From<DenyCode> for Failure {
    fn from(code: DenyCode) -> Self {
        match code {
            DenyCode::DENY_CODE_NOT_ENROLLED => Self::NotEnrolled,
            DenyCode::DENY_CODE_LOCKED => Self::Locked,
            DenyCode::DENY_CODE_NO_GRANT => Self::NoGrant,
            DenyCode::DENY_CODE_APP_UNAVAILABLE => Self::Unavailable,
            DenyCode::DENY_CODE_TARGET_UNKNOWN => Self::TargetUnknown,
            DenyCode::DENY_CODE_TASK_UNKNOWN => Self::TaskUnknown,
            DenyCode::DENY_CODE_TASK_WAITS_FOR_OWNER => Self::WaitsForOwner,
            DenyCode::DENY_CODE_RATE_LIMITED | DenyCode::DENY_CODE_LIMIT_REACHED => Self::Busy,
            DenyCode::DENY_CODE_UNSPECIFIED => Self::Protocol,
            _ => Self::Refused,
        }
    }
}

impl From<CallError> for Failure {
    fn from(error: CallError) -> Self {
        match error {
            CallError::Denied(code) => code.into(),
            CallError::Channel(_) if error.is_temporary() => Self::NodeAway,
            CallError::Interrupted | CallError::Timeout => Self::Unavailable,
            CallError::KeyRefused => Self::NotEnrolled,
            CallError::Channel(_) | CallError::Protocol | CallError::NoApprovalKey => {
                Self::Protocol
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_failure_has_its_own_code_and_text() {
        let codes: HashSet<_> = Failure::ALL.map(Failure::code).into();
        let texts: HashSet<_> = Failure::ALL.map(Failure::text).into();
        assert_eq!([codes.len(), texts.len()], [Failure::ALL.len(); 2]);
    }

    #[test]
    fn an_unknown_refusal_stays_a_refusal() {
        assert_eq!(
            Failure::from(DenyCode::DENY_CODE_ROLE_FORBIDDEN),
            Failure::Refused
        );
        assert_eq!(Failure::from(CallError::Timeout), Failure::Unavailable);
    }
}
