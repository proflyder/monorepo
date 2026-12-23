use std::future::Future;
use std::sync::Arc;

use axum::response::Response;
use home_app_auth::Principal;

use super::GatewayState;
use super::detached::detached;
use super::reply::{Rejection, openbao_error};
use crate::audit::{Action, Event};
use crate::openbao;

#[derive(Clone, Copy)]
pub(super) struct AuditScope<'a> {
    state: &'a GatewayState,
    principal: &'a str,
    action: Action,
    path: Option<&'a str>,
    key: Option<&'a str>,
}

impl<'a> AuditScope<'a> {
    pub(super) fn new(state: &'a GatewayState, principal: &'a Principal, action: Action) -> Self {
        Self {
            state,
            principal: &principal.id,
            action,
            path: None,
            key: None,
        }
    }

    pub(super) const fn principal(&self) -> &'a str {
        self.principal
    }

    pub(super) const fn at(self, path: &'a str) -> Self {
        Self {
            path: Some(path),
            ..self
        }
    }

    pub(super) const fn with_key(self, key: Option<&'a str>) -> Self {
        Self { key, ..self }
    }

    pub(super) fn record(&self, version: Option<u64>, outcome: &str) {
        self.record_detail(version, outcome, None);
    }

    pub(super) fn record_detail(&self, version: Option<u64>, outcome: &str, detail: Option<&str>) {
        self.state.audit.record(&Event {
            action: self.action,
            principal: self.principal,
            path: self.path,
            key: self.key,
            version,
            outcome,
            detail,
        });
    }

    pub(super) fn reject(
        &self,
        version: Option<u64>,
        outcome: &str,
        response: Response,
    ) -> Rejection {
        self.record(version, outcome);
        response.into()
    }

    pub(super) async fn commit<F>(
        &self,
        failed_version: Option<u64>,
        detail: Option<&'static str>,
        write: F,
    ) -> Result<u64, openbao::Error>
    where
        F: Future<Output = Result<u64, openbao::Error>> + Send + 'static,
    {
        let audit = Arc::clone(&self.state.audit);
        let action = self.action;
        let principal = self.principal.to_owned();
        let path = self.path.map(str::to_owned);
        let key = self.key.map(str::to_owned);
        detached(async move {
            let written = write.await;
            let (version, outcome, detail) = match &written {
                Ok(version) => (Some(*version), "ok", detail),
                Err(openbao::Error::Conflict) => (failed_version, "conflict", None),
                Err(_) => (failed_version, "error", None),
            };
            audit.record(&Event {
                action,
                principal: &principal,
                path: path.as_deref(),
                key: key.as_deref(),
                version,
                outcome,
                detail,
            });
            written
        })
        .await
    }

    pub(super) fn openbao(&self, version: Option<u64>, failure: openbao::Error) -> Rejection {
        self.reject(version, "error", openbao_error(failure))
    }
}
