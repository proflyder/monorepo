use std::path::{Path, PathBuf};
use std::time::Duration;

use home_chat::media::MediaStore;
use home_chat::store::{ArchivedConversation, ArchivedMessage, Store};
use tokio_util::sync::CancellationToken;

use crate::assistants::Upstream;

pub const RETRY_DELAY: Duration = Duration::from_secs(30);
const MARKER_SUFFIX: &str = "migrated";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub database: PathBuf,
    pub media: PathBuf,
}

impl Source {
    #[must_use]
    pub fn marker(&self) -> PathBuf {
        let mut name = self.database.file_name().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(MARKER_SUFFIX);
        self.database.with_file_name(name)
    }

    #[must_use]
    pub fn pending(&self) -> bool {
        self.database.exists() && !self.marker().exists()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Report {
    pub sessions: usize,
    pub messages: usize,
    pub attachments: usize,
}

pub struct Migration {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl Migration {
    pub fn new(upstream: &Upstream) -> Result<Self, String> {
        Ok(Self {
            http: super::http_client()?,
            base: super::base_url(&upstream.url),
            token: upstream.token.clone(),
        })
    }

    pub async fn run(&self, source: &Source) -> Result<Report, String> {
        let store = Store::open_read_only(&source.database).map_err(|error| error.to_string())?;
        let media = MediaStore::open(&source.media).map_err(|error| format!("media: {error}"))?;
        let mut report = Report::default();
        for session in store.export_sessions().map_err(|error| error.to_string())? {
            let messages = store
                .export_messages(&session.id)
                .map_err(|error| error.to_string())?;
            report.attachments += self.copy_attachments(&media, &messages).await?;
            let conversation = ArchivedConversation { session, messages };
            report.messages += self.import(&conversation).await?;
            report.sessions += 1;
        }
        std::fs::write(source.marker(), b"").map_err(|error| format!("marker: {error}"))?;
        Ok(report)
    }

    async fn copy_attachments(
        &self,
        media: &MediaStore,
        messages: &[ArchivedMessage],
    ) -> Result<usize, String> {
        let mut copied = 0;
        for id in attachment_ids(messages) {
            let (Ok(attachment), Ok(bytes)) = (media.get(&id), media.bytes(&id)) else {
                tracing::warn!(
                    attachment = id.as_str(),
                    "chat migration: attachment file is missing"
                );
                continue;
            };
            let response = self
                .http
                .put(format!("{}/v1/import/chat/attachments/{id}", self.base))
                .query(&[("name", attachment.name.as_str())])
                .bearer_auth(&self.token)
                .header(reqwest::header::CONTENT_TYPE, attachment.mime.as_str())
                .body(bytes)
                .send()
                .await
                .map_err(|error| format!("attachment {id}: {}", error.without_url()))?;
            if !response.status().is_success() {
                return Err(format!("attachment {id}: upstream {}", response.status()));
            }
            copied += 1;
        }
        Ok(copied)
    }

    async fn import(&self, conversation: &ArchivedConversation) -> Result<usize, String> {
        let body = serde_json::to_string(conversation).map_err(|error| error.to_string())?;
        let response = self
            .http
            .post(format!("{}/v1/import/chat/conversations", self.base))
            .bearer_auth(&self.token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|error| format!("import: {}", error.without_url()))?;
        if !response.status().is_success() {
            return Err(format!("import: upstream {}", response.status()));
        }
        let reply: serde_json::Value =
            serde_json::from_str(&response.text().await.unwrap_or_default())
                .unwrap_or(serde_json::Value::Null);
        Ok(usize::try_from(reply["imported"].as_u64().unwrap_or_default()).unwrap_or_default())
    }
}

#[must_use]
pub fn attachment_ids(messages: &[ArchivedMessage]) -> Vec<String> {
    messages
        .iter()
        .filter_map(|message| message.attachments.as_deref())
        .filter_map(|raw| serde_json::from_str::<Vec<home_chat::media::Attachment>>(raw).ok())
        .flatten()
        .map(|attachment| attachment.id)
        .collect()
}

pub async fn run_until_done(
    instance: String,
    migration: Migration,
    sources: Vec<Source>,
    cancel: CancellationToken,
) {
    for source in sources.into_iter().filter(Source::pending) {
        migrate_with_retries(&instance, &migration, &source, &cancel).await;
    }
}

async fn migrate_with_retries(
    instance: &str,
    migration: &Migration,
    source: &Source,
    cancel: &CancellationToken,
) {
    loop {
        match migration.run(source).await {
            Ok(report) => {
                tracing::info!(
                    event = "chat_migrated",
                    instance,
                    database = %source.database.display(),
                    sessions = report.sessions,
                    messages = report.messages,
                    attachments = report.attachments,
                    "chat history moved to the assistant instance"
                );
                return;
            }
            Err(reason) => tracing::warn!(
                event = "chat_migration_failed",
                instance,
                reason = reason.as_str(),
                "chat history migration failed, will retry"
            ),
        }
        tokio::select! {
            () = cancel.cancelled() => return,
            () = tokio::time::sleep(RETRY_DELAY) => {}
        }
    }
}

#[must_use]
pub fn sources(databases: &[&Path], media: &Path) -> Vec<Source> {
    databases
        .iter()
        .map(|database| Source {
            database: database.to_path_buf(),
            media: media.to_path_buf(),
        })
        .collect()
}
