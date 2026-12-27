use std::collections::BTreeMap;
use std::time::Duration;

use hub_protocol::channel::{DenyCode, GrantAction, Role};
use hub_protocol::contract::MAX_GRANT_SECONDS;
use hub_protocol::key::AppId;

use crate::{Policy, PolicyQuery, Term};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AppLimits {
    pub owner: Option<Duration>,
    pub viewer: Option<Duration>,
    pub assistant_until_revoked: bool,
}

impl AppLimits {
    #[must_use]
    pub fn for_role(&self, role: Role) -> Option<Term> {
        match role {
            Role::ROLE_OWNER => self.owner.map(Term::Timed),
            Role::ROLE_VIEWER => self.viewer.map(Term::Timed),
            Role::ROLE_ASSISTANT => self.assistant_until_revoked.then_some(Term::UntilRevoked),
            Role::ROLE_UNSPECIFIED => None,
        }
    }

    fn valid(&self) -> bool {
        let longest = Duration::from_secs(u64::from(MAX_GRANT_SECONDS));
        [self.owner, self.viewer]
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

    fn longest_term(&self, role: Role, app: &AppId) -> Option<Term> {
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
        let longest = self
            .longest_term(query.target, app)
            .ok_or(DenyCode::DENY_CODE_APP_UNKNOWN)?;
        let allowed = match (longest, query.term) {
            (Term::Timed(longest), Term::Timed(wanted)) => !wanted.is_zero() && wanted <= longest,
            (Term::UntilRevoked, Term::UntilRevoked) => {
                query.action == GrantAction::GRANT_ACTION_OPEN
            }
            _ => false,
        };
        if allowed {
            Ok(())
        } else {
            Err(DenyCode::DENY_CODE_DURATION_NOT_ALLOWED)
        }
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
            assistant_until_revoked: false,
        };
        let tasks = AppLimits {
            assistant_until_revoked: true,
            ..AppLimits::default()
        };
        let apps = BTreeMap::from([(app("terminal"), limits), (app("tasks"), tasks)]);
        Rules::new(7, apps).expect("rules")
    }

    fn query() -> PolicyQuery {
        PolicyQuery {
            approver: Role::ROLE_OWNER,
            target: Role::ROLE_OWNER,
            action: GrantAction::GRANT_ACTION_OPEN,
            app: Some(app("terminal")),
            term: Term::Timed(HOUR),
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
                    term: Term::Timed(HOUR * 2),
                    ..query()
                },
                DenyCode::DENY_CODE_DURATION_NOT_ALLOWED,
            ),
            (
                PolicyQuery {
                    term: Term::Timed(Duration::ZERO),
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
    fn only_an_assistant_has_access_until_it_is_revoked_and_only_that() {
        let tasks = PolicyQuery {
            target: Role::ROLE_ASSISTANT,
            app: Some(app("tasks")),
            term: Term::UntilRevoked,
            ..query()
        };
        assert_eq!(rules().check(&tasks), Ok(()));
        for wrong in [
            PolicyQuery {
                term: Term::Timed(HOUR),
                ..tasks.clone()
            },
            PolicyQuery {
                action: GrantAction::GRANT_ACTION_RENEW,
                ..tasks
            },
            PolicyQuery {
                term: Term::UntilRevoked,
                ..query()
            },
            PolicyQuery {
                target: Role::ROLE_VIEWER,
                term: Term::UntilRevoked,
                ..query()
            },
        ] {
            let refused = Err(DenyCode::DENY_CODE_DURATION_NOT_ALLOWED);
            assert_eq!(rules().check(&wrong), refused, "{wrong:?}");
        }
    }

    #[test]
    fn taking_access_away_works_for_an_app_that_left_the_policy() {
        let close = PolicyQuery {
            action: GrantAction::GRANT_ACTION_CLOSE,
            app: Some(app("gone")),
            term: Term::Timed(Duration::ZERO),
            ..query()
        };
        let revoke = PolicyQuery {
            action: GrantAction::GRANT_ACTION_REVOKE_CLIENT,
            app: None,
            ..close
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
    fn empty_rules_allow_no_app() {
        assert_eq!(
            Rules::default().check(&query()),
            Err(DenyCode::DENY_CODE_APP_UNKNOWN)
        );
    }
}
