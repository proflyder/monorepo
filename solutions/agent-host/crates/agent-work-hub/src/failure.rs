use hub_connector::session::CallError;
use hub_protocol::channel::DenyCode;
use hub_transport::TransportError;
use hub_transport::channel::ChannelError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    RelayAway,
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
    AgentNotAllowed,
    Refused,
    Protocol,
}

impl Failure {
    pub const ALL: [Self; 16] = [
        Self::RelayAway,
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
        Self::AgentNotAllowed,
        Self::Refused,
        Self::Protocol,
    ];

    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::RelayAway => "relay_away",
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
            Self::AgentNotAllowed => "agent_not_allowed",
            Self::Refused => "refused",
            Self::Protocol => "protocol",
        }
    }

    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::RelayAway => "Нет связи с ретранслятором агентов.",
            Self::NodeAway => "Узел с агентами не отвечает.",
            Self::NoGrant => {
                "Доступ ассистента к узлу закрыт. Откройте его в приложении Home, раздел «Машины»."
            }
            Self::Locked => "Узел заблокирован. Разблокируйте его на самом узле.",
            Self::NotEnrolled => "Помощник не зарегистрирован на узле.",
            Self::TargetNeeded => "Не указан проект.",
            Self::TargetUnknown => "На узле нет такого проекта.",
            Self::TaskUnknown => "Такая задача не найдена.",
            Self::WaitsForOwner => "Агент ждёт вашего решения. Откройте его тред в T3 Code.",
            Self::Busy => "На узле слишком много задач. Попробуйте позже.",
            Self::Unavailable => "Узел не ответил. Задача могла запуститься, проверьте её.",
            Self::TextSize => "Задача пустая или слишком длинная.",
            Self::AgentChosenByNode => "Этот узел сам выбирает агента, модель и усилие.",
            Self::AgentNotAllowed => {
                "Для этого проекта узел не разрешает такого агента, модель или усилие."
            }
            Self::Refused => "Узел отклонил запрос.",
            Self::Protocol => "Узел ответил непонятно.",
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
            DenyCode::DENY_CODE_AGENT_NOT_ALLOWED => Self::AgentNotAllowed,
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
            CallError::Channel(ChannelError::Transport(TransportError::Unreachable)) => {
                Self::RelayAway
            }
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
