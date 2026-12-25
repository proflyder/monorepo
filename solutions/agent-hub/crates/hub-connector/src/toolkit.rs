use std::io;
use std::sync::Arc;

use hub_identity::signer::{ApprovalSigner as _, SignerError};
use hub_protocol::channel::Grant;
use hub_protocol::enrolment::{Invite, InviteError};
use hub_protocol::key::{AppId, ClientId};
use tokio::task::JoinSet;

use crate::approval::{ApprovalFailure, Ask, Consent, ConsentingApprover, approve};
use crate::channels::{Channels, RelayDialers};
use crate::control::{self, ClientView, NodeView};
use crate::enrolment::{EnrolledNode, Enrolment};
use crate::history::{HistoryLine, history};
use crate::keys::ClientKeys;
use crate::registry::{Alias, Node, RegistryError, RegistryStore, StoreError};
use crate::report::{NodeReport, Report};
use crate::session::CallError;

#[derive(Debug, thiserror::Error)]
pub enum ActionError {
    #[error(transparent)]
    Invite(#[from] InviteError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Call(#[from] CallError),
    #[error(transparent)]
    Approval(#[from] ApprovalFailure),
    #[error(transparent)]
    Signer(#[from] SignerError),
    #[error("the output cannot be written: {0}")]
    Output(#[from] io::Error),
}

impl From<RegistryError> for ActionError {
    fn from(error: RegistryError) -> Self {
        Self::Store(error.into())
    }
}

pub struct Toolkit<K, C, D> {
    pub keys: K,
    pub consent: C,
    pub channels: Arc<Channels<D>>,
    pub registry: RegistryStore,
}

impl<K: ClientKeys, C: Consent, D: RelayDialers> Toolkit<K, C, D> {
    pub fn node(&self, alias: &Alias) -> Result<Node, ActionError> {
        Ok(self.registry.load()?.node(alias)?.clone())
    }

    async fn approval_key(&self) -> Result<K::Approval, SignerError> {
        match self.keys.approval() {
            Err(SignerError::Invalidated) => self.keys.create_approval().await,
            other => other,
        }
    }

    pub async fn enrol(
        &self,
        invite: &str,
        alias: Option<Alias>,
        show_code: impl FnOnce(&str) -> io::Result<()>,
    ) -> Result<(Alias, EnrolledNode), ActionError> {
        let invite = Invite::parse(invite.trim())?;
        self.registry
            .load()?
            .check_new(invite.node_key, alias.as_ref())?;
        let enrolment = self.begin(invite).await?;
        show_code(enrolment.code())?;
        let enrolled = enrolment.enrol().await?;
        let alias = self.registry.update(|registry| {
            registry.add(
                enrolled.endpoint.clone(),
                alias,
                &enrolled.node_name,
                enrolled.apps.clone(),
            )
        })?;
        Ok((alias, enrolled))
    }

    pub async fn replace_approval_key(
        &self,
        invite: &str,
        show_code: impl FnOnce(&str) -> io::Result<()>,
    ) -> Result<(), ActionError> {
        let enrolment = self.begin(Invite::parse(invite.trim())?).await?;
        show_code(enrolment.code())?;
        Ok(enrolment.replace_approval_key().await?)
    }

    async fn begin(&self, invite: Invite) -> Result<Enrolment<D>, ActionError> {
        let approval = self.approval_key().await?.key().clone();
        Ok(Enrolment::begin(&self.channels, invite, Some(approval)).await?)
    }

    pub async fn ask(&self, alias: &Alias, ask: &Ask) -> Result<Option<Grant>, ActionError> {
        let node = self.node(alias)?;
        let approver = ConsentingApprover {
            consent: &self.consent,
            signer: self.keys.approval()?,
        };
        let mut session = self.channels.session(&node.endpoint).await?;
        let own = self.channels.client();
        Ok(approve(&mut session, &own, &node.alias, ask, &approver).await?)
    }

    pub async fn close(&self, alias: &Alias, app: &AppId) -> Result<bool, ActionError> {
        let node = self.node(alias)?;
        let mut session = self.channels.session(&node.endpoint).await?;
        Ok(control::close(&mut session, app).await?)
    }

    pub async fn lock(&self, alias: &Alias) -> Result<u32, ActionError> {
        let node = self.node(alias)?;
        let mut session = self.channels.session(&node.endpoint).await?;
        Ok(control::lock(&mut session).await?)
    }

    pub async fn clients(&self, alias: &Alias) -> Result<Vec<ClientView>, ActionError> {
        let node = self.node(alias)?;
        let mut session = self.channels.session(&node.endpoint).await?;
        Ok(control::clients(&mut session).await?)
    }

    pub async fn history(
        &self,
        alias: &Alias,
        before: u64,
    ) -> Result<Vec<HistoryLine>, ActionError> {
        let node = self.node(alias)?;
        let mut session = self.channels.session(&node.endpoint).await?;
        Ok(history(&mut session, before).await?)
    }

    pub async fn report(&self) -> Result<Report, ActionError> {
        let mut views = JoinSet::new();
        for (place, node) in self.registry.load()?.nodes().iter().cloned().enumerate() {
            let channels = self.channels.clone();
            views.spawn(async move {
                let view = view(&channels, &node).await;
                (place, node, view)
            });
        }
        let mut views = views.join_all().await;
        views.sort_by_key(|(place, ..)| *place);
        let mut nodes = Vec::with_capacity(views.len());
        for (_, node, view) in views {
            let node = self.with_new_apps(node, &view)?;
            nodes.push(NodeReport::new(&node, &view));
        }
        Ok(Report {
            client_id: self.client(),
            nodes,
        })
    }

    #[must_use]
    pub fn client(&self) -> ClientId {
        self.channels.client()
    }

    fn with_new_apps(
        &self,
        node: Node,
        view: &Result<NodeView, CallError>,
    ) -> Result<Node, ActionError> {
        let Ok(view) = view else {
            return Ok(node);
        };
        let mut offered = view.apps.iter().map(|app| &app.app);
        if offered.all(|app| node.address(app).is_some()) {
            return Ok(node);
        }
        let apps = view.apps.iter().map(|app| app.app.clone());
        let updated = self.registry.update(|registry| {
            registry.add_apps(&node.alias, apps)?;
            registry.node(&node.alias).cloned()
        })?;
        Ok(updated)
    }
}

async fn view<D: RelayDialers>(channels: &Channels<D>, node: &Node) -> Result<NodeView, CallError> {
    let mut session = channels.session(&node.endpoint).await?;
    control::view(&mut session, &channels.client()).await
}
