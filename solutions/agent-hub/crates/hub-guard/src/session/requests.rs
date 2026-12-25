use hub_protocol::channel::client_frame::Request;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{DenyCode, Enrol, ReplaceApprovalKey};
use hub_transport::ByteStream;
use tokio::time::sleep;

use super::{Next, Session, Standing, blocking, denied, violation};
use crate::access::{
    Access, Caller, EnrolmentRequest, Finished, PendingEnrolment, Refusal, Registration,
};
use crate::dial::AppDialer;
use crate::state::Client;

impl<D: AppDialer, S: ByteStream> Session<'_, D, S> {
    pub(super) async fn known(
        &mut self,
        first: bool,
        registration: &Registration,
        standing: &mut Standing<'_>,
        request: Request,
    ) -> Next {
        let access = &self.sessions.access;
        let id = hub_protocol::key::ClientId::from(self.peer.digest());
        let client = match access.admit_request(&id) {
            Ok(client) => client,
            Err(refusal) if refusal.code == DenyCode::DENY_CODE_NOT_ENROLLED => {
                return Next::Last(denied(refusal));
            }
            Err(refusal) => return Next::Reply(denied(refusal)),
        };
        match request {
            Request::OpenApp(request) if first => {
                let registration = registration.clone();
                let leased = blocking(access, move |access| {
                    access.lease(&client, &registration, &request.app_id)
                });
                match leased.await {
                    Ok(lease) => Next::Stream(Box::new(lease)),
                    Err(refusal) => Next::Reply(denied(refusal)),
                }
            }
            Request::OpenApp(_) => Next::Last(violation()),
            Request::PrepareEnrolment(request) => self.prepare(&Some(client.id()), &request),
            Request::Enrol(request) => self.enrol(standing, Some(client), *request).await,
            Request::ReplaceApprovalKey(request) => {
                self.replace_approval_key(standing, &client, *request).await
            }
            Request::Task(request) => Next::Reply(self.task(client, *request).await),
            request => {
                let caller = Caller {
                    client,
                    connection: registration.id,
                    exporter: self.exporter,
                };
                let answered = blocking(access, move |access| answer(access, &caller, request));
                Next::Reply(answered.await.unwrap_or_else(denied))
            }
        }
    }

    pub(super) async fn enrol(
        &mut self,
        standing: &mut Standing<'_>,
        known: Option<Client>,
        request: Enrol,
    ) -> Next {
        let Some(keys) = self.prepared.take() else {
            return Next::Last(violation());
        };
        let peer = self.peer.clone();
        let prepared = blocking(&self.sessions.access, move |access| {
            let enrolled = known.map(|client| client.id());
            access.prepare_enrolment(&EnrolmentRequest::enrol(keys, &peer, enrolled, &request))
        });
        self.confirm(standing, prepared.await).await
    }

    async fn replace_approval_key(
        &mut self,
        standing: &mut Standing<'_>,
        client: &Client,
        request: ReplaceApprovalKey,
    ) -> Next {
        let Some(keys) = self.prepared.take() else {
            return Next::Last(violation());
        };
        let (peer, id) = (self.peer.clone(), client.id());
        let prepared = blocking(&self.sessions.access, move |access| {
            access.prepare_enrolment(&EnrolmentRequest::replace(keys, &peer, id, &request))
        });
        self.confirm(standing, prepared.await).await
    }

    async fn confirm(
        &mut self,
        standing: &mut Standing<'_>,
        prepared: Result<PendingEnrolment, Refusal>,
    ) -> Next {
        let mut pending = match prepared {
            Ok(pending) => pending,
            Err(refusal) => return Next::Last(denied(refusal)),
        };
        standing.keep();
        let confirmed = tokio::select! {
            confirmed = &mut pending.confirmed => confirmed.ok(),
            () = sleep(pending.time_left) => None,
            () = self.channel.interrupted() => None,
        };
        let finished = blocking(&self.sessions.access, move |access| match confirmed {
            Some(report) => access.finish_enrolment(pending, report),
            None => Err(access.decline_enrolment(&pending)),
        });
        match finished.await {
            Ok(Finished::Enrolled(enrolled)) => Next::Reply(enrolled.into()),
            Ok(Finished::Replaced(replaced)) => Next::Reply(replaced.into()),
            Err(refusal) => Next::Last(denied(refusal)),
        }
    }
}

fn answer(access: &Access, caller: &Caller, request: Request) -> Result<Response, Refusal> {
    let client = &caller.client;
    match request {
        Request::Challenge(request) => access.challenge(caller, &request).map(Response::from),
        Request::Approval(envelope) => access.approve(caller, &envelope).map(Response::from),
        Request::CloseGrant(request) => access.close_own(client, &request).map(Response::from),
        Request::Lock(_) => access.lock(Some(client)).map(Response::from),
        Request::NodeStatus(_) => Ok(access.status(client).into()),
        Request::ListGrants(_) => Ok(access.list_grants(client).into()),
        Request::ListClients(_) => access.list_clients(client).map(Response::from),
        Request::ListHistory(request) => access.history(client, &request).map(Response::from),
        Request::OpenApp(_)
        | Request::PrepareEnrolment(_)
        | Request::Enrol(_)
        | Request::ReplaceApprovalKey(_)
        | Request::Task(_) => Err(DenyCode::DENY_CODE_REQUEST_UNSUPPORTED.into()),
    }
}
