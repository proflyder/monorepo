use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use hub_protocol::channel::{DenyCode, GrantAction, Role};
use hub_protocol::contract::MAX_GRANT_SECONDS;
use hub_protocol::key::AppId;

use crate::{Policy, PolicyQuery};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AppLimits {
    pub owner: Option<Duration>,
    pub viewer: Option<Duration>,
    pub assistant: Option<Duration>,
}

impl AppLimits {
    #[must_use]
    pub const fn for_role(&self, role: Role) -> Option<Duration> {
        match role {
            Role::ROLE_OWNER => self.owner,
            Role::ROLE_VIEWER => self.viewer,
            Role::ROLE_ASSISTANT => self.assistant,
            Role::ROLE_UNSPECIFIED => None,
        }
    }

    fn valid(&self) -> bool {
        let longest = Duration::from_secs(u64::from(MAX_GRANT_SECONDS));
        [self.owner, self.viewer, self.assistant]
            .into_iter()
            .flatten()
            .all(|limit| limit >= Duration::from_secs(1) && limit <= longest)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a maximum duration is outside 1 second to 30 days")]
pub struct LimitOutOfRange;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    revision: u64,
    apps: BTreeMap<AppId, AppLimits>,
}

impl Rules {
    pub fn new(revision: u64, apps: BTreeMap<AppId, AppLimits>) -> Result<Self, LimitOutOfRange> {
        if apps.values().all(AppLimits::valid) {
            Ok(Self { revision, apps })
        } else {
            Err(LimitOutOfRange)
        }
    }
}

impl Policy for Rules {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn max_duration(&self, role: Role, app: &AppId) -> Option<Duration> {
        self.apps.get(app).and_then(|limits| limits.for_role(role))
    }

    fn check(&self, query: &PolicyQuery) -> Result<(), DenyCode> {
        if query.approver != Role::ROLE_OWNER {
            return Err(DenyCode::DENY_CODE_ROLE_FORBIDDEN);
        }
        let app = match (query.action, &query.app) {
            (GrantAction::GRANT_ACTION_CLOSE, Some(_))
            | (GrantAction::GRANT_ACTION_REVOKE_CLIENT, None) => return Ok(()),
            (GrantAction::GRANT_ACTION_OPEN | GrantAction::GRANT_ACTION_RENEW, Some(app)) => app,
            _ => return Err(DenyCode::DENY_CODE_PROTOCOL_VIOLATION),
        };
        let limit = self
            .max_duration(query.target, app)
            .ok_or(DenyCode::DENY_CODE_APP_UNKNOWN)?;
        if query.duration.is_zero() || query.duration > limit {
            return Err(DenyCode::DENY_CODE_DURATION_NOT_ALLOWED);
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct LivePolicy(RwLock<Arc<Rules>>);

impl LivePolicy {
    #[must_use]
    pub fn new(rules: Rules) -> Self {
        Self(RwLock::new(Arc::new(rules)))
    }

    pub fn replace(&self, rules: Rules) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(rules);
    }

    fn current(&self) -> Arc<Rules> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Policy for LivePolicy {
    fn revision(&self) -> u64 {
        self.current().revision()
    }

    fn max_duration(&self, role: Role, app: &AppId) -> Option<Duration> {
        self.current().max_duration(role, app)
    }

    fn check(&self, query: &PolicyQuery) -> Result<(), DenyCode> {
        self.current().check(query)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    fn app(name: &str) -> AppId {
        AppId::parse(name).expect("app")
    }

    fn rules() -> Rules {
        let limits = AppLimits {
            owner: Some(HOUR * 8),
            viewer: Some(HOUR),
            assistant: None,
        };
        Rules::new(7, BTreeMap::from([(app("terminal"), limits)])).expect("rules")
    }

    fn query() -> PolicyQuery {
        PolicyQuery {
            approver: Role::ROLE_OWNER,
            target: Role::ROLE_OWNER,
            action: GrantAction::GRANT_ACTION_OPEN,
            app: Some(app("terminal")),
            duration: HOUR,
        }
    }

    #[test]
    fn a_grant_needs_an_owner_a_listed_app_and_an_allowed_time() {
        let rules = rules();
        assert_eq!(rules.check(&query()), Ok(()));
        for (query, code) in [
            (
                PolicyQuery {
                    approver: Role::ROLE_VIEWER,
                    ..query()
                },
                DenyCode::DENY_CODE_ROLE_FORBIDDEN,
            ),
            (
                PolicyQuery {
                    approver: Role::ROLE_ASSISTANT,
                    ..query()
                },
                DenyCode::DENY_CODE_ROLE_FORBIDDEN,
            ),
            (
                PolicyQuery {
                    app: Some(app("other")),
                    ..query()
                },
                DenyCode::DENY_CODE_APP_UNKNOWN,
            ),
            (
                PolicyQuery {
                    target: Role::ROLE_ASSISTANT,
                    ..query()
                },
                DenyCode::DENY_CODE_APP_UNKNOWN,
            ),
            (
                PolicyQuery {
                    target: Role::ROLE_VIEWER,
                    duration: HOUR * 2,
                    ..query()
                },
                DenyCode::DENY_CODE_DURATION_NOT_ALLOWED,
            ),
            (
                PolicyQuery {
                    duration: Duration::ZERO,
                    ..query()
                },
                DenyCode::DENY_CODE_DURATION_NOT_ALLOWED,
            ),
            (
                PolicyQuery {
                    app: None,
                    ..query()
                },
                DenyCode::DENY_CODE_PROTOCOL_VIOLATION,
            ),
            (
                PolicyQuery {
                    action: GrantAction::GRANT_ACTION_UNSPECIFIED,
                    ..query()
                },
                DenyCode::DENY_CODE_PROTOCOL_VIOLATION,
            ),
        ] {
            assert_eq!(rules.check(&query), Err(code), "{query:?}");
        }
    }

    #[test]
    fn taking_access_away_works_for_an_app_that_left_the_policy() {
        let close = PolicyQuery {
            action: GrantAction::GRANT_ACTION_CLOSE,
            app: Some(app("gone")),
            duration: Duration::ZERO,
            ..query()
        };
        let revoke = PolicyQuery {
            action: GrantAction::GRANT_ACTION_REVOKE_CLIENT,
            app: None,
            ..close.clone()
        };
        assert_eq!(rules().check(&close), Ok(()));
        assert_eq!(rules().check(&revoke), Ok(()));
    }

    #[test]
    fn a_limit_outside_the_format_is_refused() {
        for limit in [
            Duration::ZERO,
            Duration::from_secs(u64::from(MAX_GRANT_SECONDS) + 1),
        ] {
            let limits = AppLimits {
                owner: Some(limit),
                ..AppLimits::default()
            };
            assert_eq!(
                Rules::new(1, BTreeMap::from([(app("terminal"), limits)])),
                Err(LimitOutOfRange)
            );
        }
    }

    #[test]
    fn an_empty_live_policy_allows_no_app() {
        let live = LivePolicy::new(rules());
        assert_eq!(live.check(&query()), Ok(()));
        assert_eq!(live.revision(), 7);
        live.replace(Rules::default());
        assert_eq!(live.check(&query()), Err(DenyCode::DENY_CODE_APP_UNKNOWN));
    }
}
