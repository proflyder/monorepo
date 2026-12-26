use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hub_identity::account::Account;
use hub_protocol::key::{AppId, ClientId};
use hub_transport::ByteStream;
use tokio::io::{BufReader, ReadHalf, WriteHalf, split};
use tokio::sync::oneshot;
use tokio::time::{sleep, timeout};

use super::protocol::{
    ClientInfo, Command, EnrolmentStep, GrantInfo, NodeInfo, Reply, read, write,
};
use crate::access::{Access, INVITE_TTL, Invitation, NewClient, OpenInvite, Purpose, Refusal};
use crate::config::LiveConfig;
use crate::platform::LocalListener;
use crate::unix_ms;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
const ACCEPT_PAUSE: Duration = Duration::from_secs(1);

pub struct ControlServer {
    pub access: Arc<Access>,
    pub config: Arc<LiveConfig>,
    pub administrator: Account,
}

struct Conversation {
    reader: BufReader<ReadHalf<Box<dyn ByteStream>>>,
    writer: WriteHalf<Box<dyn ByteStream>>,
}

impl Conversation {
    async fn reply(&mut self, reply: &Reply) -> io::Result<()> {
        write(&mut self.writer, reply).await
    }

    async fn command(&mut self) -> io::Result<Option<Command>> {
        read(&mut self.reader).await
    }
}

impl ControlServer {
    pub fn bind(path: &Path) -> io::Result<LocalListener> {
        LocalListener::private(path)
    }

    pub async fn run(self, listener: LocalListener) {
        let server = Arc::new(self);
        loop {
            match listener.accept().await {
                Ok(local) if local.user == server.administrator => {
                    let (reader, writer) = split(local.stream);
                    let conversation = Conversation {
                        reader: BufReader::new(reader),
                        writer,
                    };
                    let server = server.clone();
                    tokio::spawn(async move {
                        if let Err(error) = server.converse(conversation).await {
                            tracing::debug!(%error, "a control connection ended early");
                        }
                    });
                }
                Ok(local) => {
                    tracing::warn!(
                        user = %local.user,
                        "a foreign account called the control socket"
                    );
                }
                Err(error) => {
                    tracing::warn!(%error, "the control socket failed");
                    sleep(ACCEPT_PAUSE).await;
                }
            }
        }
    }

    async fn converse(&self, mut conversation: Conversation) -> io::Result<()> {
        let received = timeout(COMMAND_TIMEOUT, conversation.command()).await??;
        let Some(command) = received else {
            return Ok(());
        };
        let invitation = match command {
            Command::Enrol {
                name,
                role,
                apps,
                require_attestation,
            } => {
                let apps = apps
                    .iter()
                    .map(|app| AppId::parse(app))
                    .collect::<Result<_, _>>();
                apps.map(|apps| Invitation {
                    purpose: Purpose::Enrol(NewClient {
                        name,
                        role: role.into(),
                        apps,
                    }),
                    require_attestation,
                })
            }
            Command::ReplaceApprovalKey {
                client,
                require_attestation,
            } => ClientId::parse(&client).map(|client| Invitation {
                purpose: Purpose::ReplaceApprovalKey(client),
                require_attestation,
            }),
            command => {
                let reply = self.answer(command).await;
                return conversation.reply(&reply).await;
            }
        };
        let reply = match invitation {
            Ok(invitation) => self
                .enrol(&mut conversation, invitation)
                .await?
                .unwrap_or_else(Reply::Error),
            Err(error) => Reply::Error(error.to_string()),
        };
        conversation.reply(&reply).await
    }

    async fn answer(&self, command: Command) -> Reply {
        let (access, config) = (self.access.clone(), self.config.clone());
        tokio::task::spawn_blocking(move || answer(&access, &config, command))
            .await
            .unwrap_or_else(|_| Reply::Error("internal error".to_owned()))
    }

    async fn enrol(
        &self,
        conversation: &mut Conversation,
        invitation: Invitation,
    ) -> io::Result<Result<Reply, String>> {
        let OpenInvite { mut ticket, text } = match self.access.open_enrolment(invitation) {
            Ok(open) => open,
            Err(error) => return Ok(Err(error.to_string())),
        };
        let invite = EnrolmentStep::Invite {
            text,
            valid_s: INVITE_TTL.as_secs(),
        };
        conversation.reply(&Reply::Enrolment(invite)).await?;
        let candidate = tokio::select! {
            candidate = &mut ticket.candidate => candidate,
            () = sleep(INVITE_TTL) => return Ok(Err("no device answered in time".to_owned())),
            _ = conversation.command() => return Ok(Err("cancelled".to_owned())),
        };
        let candidate = match candidate {
            Ok(Ok(candidate)) => candidate,
            Ok(Err(error)) => return Ok(Err(error.to_string())),
            Err(_) => return Ok(Err("the enrolment was cancelled".to_owned())),
        };
        let step = EnrolmentStep::Candidate {
            client: candidate.client.to_string(),
            code: candidate.code,
            attested: candidate.attested,
        };
        conversation.reply(&Reply::Enrolment(step)).await?;
        let decision = timeout(INVITE_TTL, conversation.command()).await;
        if !matches!(decision, Ok(Ok(Some(Command::Confirm)))) {
            return Ok(Err("not confirmed".to_owned()));
        }
        let (report, outcome) = oneshot::channel();
        if candidate.confirm.send(report).is_err() {
            return Ok(Err("the device left before the confirmation".to_owned()));
        }
        Ok(match outcome.await {
            Ok(Ok(client)) => Ok(Reply::Enrolment(EnrolmentStep::Finished {
                client: client.to_string(),
            })),
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => Err("the enrolment was cancelled".to_owned()),
        })
    }
}

fn answer(access: &Access, config: &LiveConfig, command: Command) -> Reply {
    let result = match command {
        Command::Status => Ok(Reply::Status(status(access, config))),
        Command::Clients => Ok(Reply::Clients(clients(access))),
        Command::Grants => Ok(Reply::Grants(grants(access))),
        Command::CloseGrant { client, app } => ids(&client, &app).and_then(|(client, app)| {
            access
                .close_locally(&client, &app)
                .map(|was_open| Reply::Closed { was_open })
                .map_err(refused)
        }),
        Command::Revoke { client } => ClientId::parse(&client)
            .map_err(|error| error.to_string())
            .and_then(|client| access.revoke_locally(&client).map_err(refused))
            .map(|()| Reply::Revoked { clients: 1 }),
        Command::RevokeAll => revoke_all(access),
        Command::Lock => access
            .lock(None)
            .map(|result| Reply::Locked {
                closed_grants: result.closed_grants,
            })
            .map_err(refused),
        Command::Unlock => access.unlock().map(|()| Reply::Done).map_err(refused),
        Command::Confirm | Command::Enrol { .. } | Command::ReplaceApprovalKey { .. } => {
            Err("no enrolment is open".to_owned())
        }
    };
    result.unwrap_or_else(Reply::Error)
}

fn refused(refusal: Refusal) -> String {
    refusal.to_string()
}

fn ids(client: &str, app: &str) -> Result<(ClientId, AppId), String> {
    ClientId::parse(client)
        .and_then(|client| Ok((client, AppId::parse(app)?)))
        .map_err(|error| error.to_string())
}

fn revoke_all(access: &Access) -> Result<Reply, String> {
    let clients = access.enrolled_clients();
    let mut failed = None;
    for client in &clients {
        if let Err(refusal) = access.revoke_locally(&client.id()) {
            failed = Some(refused(refusal));
        }
    }
    failed.map_or(
        Ok(Reply::Revoked {
            clients: clients.len(),
        }),
        Err,
    )
}

fn status(access: &Access, config: &LiveConfig) -> NodeInfo {
    let current = config.current();
    NodeInfo {
        node_id: access.node_id().to_string(),
        node_name: current.node_name.clone(),
        relay_address: current.relay.address.to_string(),
        locked: access.is_locked(),
        ready: access.is_ready(),
        clients: access.enrolled_clients().len(),
        open_grants: access.open_grants().len(),
    }
}

fn clients(access: &Access) -> Vec<ClientInfo> {
    let info = |client: crate::state::Client| ClientInfo {
        id: client.id().to_string(),
        role: client.role.into(),
        apps: client.apps.iter().map(AppId::to_string).collect(),
        last_seen_unix_ms: unix_ms(client.last_seen),
        name: client.name,
    };
    access.enrolled_clients().into_iter().map(info).collect()
}

fn grants(access: &Access) -> Vec<GrantInfo> {
    access
        .grant_messages()
        .into_iter()
        .map(|grant| GrantInfo {
            client: grant.client_id,
            app: grant.app_id,
            remaining_s: (!grant.until_revoked).then_some(grant.remaining_s),
            open_streams: grant.open_streams,
        })
        .collect()
}
