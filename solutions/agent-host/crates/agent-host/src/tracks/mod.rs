pub mod github;
pub mod keys;
pub mod mcp;
pub mod store;
pub mod text;
pub mod title;
pub mod worker;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use home_chat::palette::{HeaderAction, HeaderActionKind, HeaderKind, SessionHeader, StatusCount};

use home_chat::{Chat, SystemSession};
use home_secret::Token;
use serde::Deserialize;
use serde_json::json;

pub use store::{
    ReplyState, Track, TrackReply, TrackStatus, TrackStore, Upsert, Worker, WorkerState,
};
pub use worker::*;

use crate::config::{InstanceConfig, McpServer};
use crate::host::Host;
use crate::telegram::fill;
use crate::watch::{
    self, Card, Clock, Delivery, EDIT_ACTION, Item, Pressed, SEND_ACTION, SKIP_ACTION, WatchTurn,
};
use crate::writes;

pub const SERVER: &str = "tracks";
pub const TOKEN_ENV: &str = "AGENT_HOST_TRACKS_MCP_TOKEN";
pub const TOOL_PATTERN: &str = "mcp__tracks__*";
pub const CHANNEL: &str = "tracks";
pub const SESSION: &str = "tracks";
pub const SYNC_COMMAND: &str = "/sync";
pub const REPLY_CHANNEL: &str = "tracks.action.reply";
pub const REFRESH_ACTION: &str = "track-refresh";
pub const CLOSE_ACTION: &str = "track-close";
pub const PROPOSE_ACTION: &str = "track-propose";
const DATABASE: &str = "tracks.sqlite";
const CARDS_SHOWN: usize = 20;
const DEFAULT_TITLE: &str = "Tracks";

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TracksConfig {
    pub listen: String,
    #[serde(default = "default_title")]
    pub session_title: String,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub connectors: Vec<String>,
    #[serde(default)]
    pub worker_prompt: Option<String>,
    #[serde(default)]
    pub refresh_watch: Option<String>,
    #[serde(default)]
    pub github: Option<github::GithubConfig>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverlayTracks {
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub connectors: Vec<String>,
    #[serde(default)]
    pub worker_prompt: Option<String>,
    #[serde(default)]
    pub refresh_watch: Option<String>,
    #[serde(default)]
    pub github: Option<github::GithubConfig>,
}

pub const WORKER_PROMPT_EXTRA_CHARS: usize = 2000;

fn default_title() -> String {
    DEFAULT_TITLE.to_owned()
}

impl TracksConfig {
    pub fn merge(&mut self, extra: &OverlayTracks) {
        self.tools.extend(extra.tools.iter().cloned());
        self.connectors.extend(extra.connectors.iter().cloned());
        if extra.worker_prompt.is_some() {
            self.worker_prompt.clone_from(&extra.worker_prompt);
        }
        if extra.refresh_watch.is_some() {
            self.refresh_watch.clone_from(&extra.refresh_watch);
        }
        if extra.github.is_some() {
            self.github.clone_from(&extra.github);
        }
    }
}

pub fn validate(config: &InstanceConfig) -> Result<(), String> {
    let Some(tracks) = &config.tracks else {
        return Ok(());
    };
    if !crate::config::is_loopback(&tracks.listen) {
        return Err("tracks.listen must be a loopback address".into());
    }
    if tracks.session_title.trim().is_empty() {
        return Err("tracks.session_title must not be empty".into());
    }
    if config
        .mcp_servers
        .get(SERVER)
        .is_some_and(|server| !server.builtin)
    {
        return Err(format!(
            "mcp_servers.{SERVER} is reserved for the built-in track tools"
        ));
    }
    if tracks
        .tools
        .iter()
        .chain(&tracks.connectors)
        .any(|pattern| pattern.trim().is_empty())
    {
        return Err("tracks: tool patterns must not be empty".into());
    }
    if let Some(extra) = &tracks.worker_prompt {
        if extra.trim().is_empty() {
            return Err("tracks.worker_prompt must not be empty".into());
        }
        if extra.chars().count() > WORKER_PROMPT_EXTRA_CHARS {
            return Err(format!(
                "tracks.worker_prompt must be at most {WORKER_PROMPT_EXTRA_CHARS} characters"
            ));
        }
    }
    if let Some(id) = &tracks.refresh_watch
        && !config.watches.iter().any(|watch| &watch.id == id)
    {
        return Err(format!("tracks.refresh_watch: unknown watch {id}"));
    }
    if let Some(github) = &tracks.github {
        github.check()?;
    }
    if !tracks.connectors.is_empty() {
        watch::check_connectors(config, "tracks")?;
    }
    Ok(())
}

pub fn install_channels(config: &mut InstanceConfig) -> Result<(), String> {
    let Some(tracks) = config.tracks.clone() else {
        return Ok(());
    };
    for name in [CHANNEL, REPLY_CHANNEL] {
        if config.channels.contains_key(name) {
            return Err(format!("channels.{name} is reserved for tracks"));
        }
    }
    let base = watch::base_channel(config, tracks.channel.as_ref())
        .ok_or("tracks: no channel to run in")?;
    let channel = watch::derive_channel(config, &base, &tracks.tools, &tracks.connectors)
        .map_err(|error| format!("tracks: {error}"))?;
    let mut reply = channel.clone();
    reply.write_scopes = vec![format!("{}{}", writes::ACTION_SCOPE, writes::REPLY_ACTION)];
    config.channels.insert(CHANNEL.to_owned(), channel);
    config.channels.insert(REPLY_CHANNEL.to_owned(), reply);
    Ok(())
}

pub fn register(config: &mut InstanceConfig, token: &str) {
    let Some(tracks) = &config.tracks else {
        return;
    };
    let mut headers = BTreeMap::new();
    headers.insert(
        "Authorization".to_owned(),
        format!("Bearer ${{{TOKEN_ENV}}}"),
    );
    config.mcp_servers.insert(
        SERVER.to_owned(),
        McpServer {
            url: format!("http://{}/mcp", tracks.listen),
            token_env: None,
            headers,
            builtin: true,
            description: Some("the owner's long-running tracks".to_owned()),
            login: None,
        },
    );
    if let Some(process) = config.process_mut() {
        process
            .secret_env
            .0
            .insert(TOKEN_ENV.to_owned(), token.to_owned());
    }
}

#[must_use]
pub fn status_label(status: TrackStatus) -> &'static str {
    match status {
        TrackStatus::WaitingMe => text::WAITING_ME,
        TrackStatus::WaitingOthers => text::WAITING_OTHERS,
        TrackStatus::InProgress => text::IN_PROGRESS,
        TrackStatus::Done => text::DONE,
    }
}

const DAY_MILLIS: i64 = 86_400_000;
const WEEK_DAYS: i64 = 7;

#[must_use]
pub fn updated_text(updated_ms: i64, now_ms: i64) -> String {
    let days = now_ms.saturating_sub(updated_ms).max(0) / DAY_MILLIS;
    match days {
        0 => text::TODAY.to_owned(),
        1 => text::YESTERDAY.to_owned(),
        days if days < WEEK_DAYS => fill(text::DAYS_AGO, &[("count", &days.to_string())]),
        days => fill(
            text::WEEKS_AGO,
            &[("count", &(days / WEEK_DAYS).to_string())],
        ),
    }
}

#[must_use]
pub fn source_url(track: &Track) -> Option<&str> {
    track
        .links
        .iter()
        .map(|link| link.url.trim())
        .find(|url| crate::markup::is_link_url(url))
}

pub(crate) fn shown_title(track: &Track) -> &str {
    match track.title.trim() {
        "" => track.id.as_str(),
        title => title,
    }
}

#[must_use]
pub fn card_text(track: &Track, now: i64) -> String {
    let title = shown_title(track);
    let heading =
        source_url(track).map_or_else(|| title.to_owned(), |url| crate::markup::link(title, url));
    let meta = fill(
        text::META_LINE,
        &[
            ("status", &status_label(track.status).to_lowercase()),
            ("updated", &updated_text(track.updated, now)),
        ],
    );
    let mut lines = vec![
        crate::markup::bold_line(&heading),
        crate::markup::italic(&meta),
    ];
    if !track.next_step.trim().is_empty() {
        lines.push(fill(text::NEXT_LINE, &[("next", track.next_step.trim())]));
    }
    if let Some(links) = watch::links_line(&track.links) {
        lines.push(String::new());
        lines.push(links);
    }
    if let Some(reply) = track.open_reply() {
        lines.push(String::new());
        lines.push(watch::reply_text(&reply.reply()));
    }
    lines.join("\n")
}

#[must_use]
pub fn card_view(track: &Track, now: i64, actions: &[(String, String)]) -> home_chat::model::Card {
    let meta = fill(
        text::META_LINE,
        &[
            ("status", status_label(track.status)),
            ("updated", &updated_text(track.updated, now)),
        ],
    );
    let next = track.next_step.trim();
    let open = TrackStatus::OPEN.contains(&track.status) || !actions.is_empty();
    home_chat::model::Card {
        title: shown_title(track).to_owned(),
        meta: Some(meta),
        body: if next.is_empty() {
            String::new()
        } else {
            fill(text::NEXT_LINE, &[("next", next)])
        },
        links: crate::cards::links_of(&track.links),
        actions: crate::cards::actions_of(actions),
        reply: track.open_reply().map(|reply| {
            let reply = reply.reply();
            home_chat::model::CardReply {
                label: watch::reply_place(&reply),
                draft: reply.draft.trim().to_owned(),
            }
        }),
        state: if open {
            home_chat::model::CardState::Open
        } else {
            home_chat::model::CardState::Done
        },
        state_note: None,
    }
}

fn summary_line(track: &Track) -> String {
    let id = source_url(track).map_or_else(
        || track.id.clone(),
        |url| crate::markup::link(&track.id, url),
    );
    let next = match track.next_step.trim() {
        "" => String::new(),
        next => format!(" — {}", crate::markup::italic(next)),
    };
    format!("- {id} {}{next}", shown_title(track))
}

#[must_use]
pub fn summary_text(tracks: &[Track]) -> String {
    if tracks.is_empty() {
        return text::EMPTY_TEXT.to_owned();
    }
    let mut sections = vec![fill(
        text::SUMMARY_HEADER,
        &[("count", &tracks.len().to_string())],
    )];
    for status in TrackStatus::OPEN {
        let group: Vec<&Track> = tracks
            .iter()
            .filter(|track| track.status == status)
            .collect();
        if group.is_empty() {
            continue;
        }
        let mut lines = vec![fill(
            text::GROUP_HEADER,
            &[
                ("status", status_label(status)),
                ("count", &group.len().to_string()),
            ],
        )];
        lines.extend(group.into_iter().map(summary_line));
        sections.push(lines.join("\n"));
    }
    sections.join("\n\n")
}

fn track_context(track: &Track) -> String {
    serde_json::to_string_pretty(track).unwrap_or_else(|_| track.id.clone())
}

pub struct Tracks {
    pub store: TrackStore,
    host: Arc<Host>,
    chat: Arc<Chat>,
    pub(crate) token: Token,
    pub(crate) clock: Clock,
    delivery: Mutex<Option<Arc<dyn Delivery>>>,
    syncing: Arc<AtomicBool>,
    interrupted: Mutex<Vec<Unsettled>>,
    resolving: tokio::sync::Mutex<()>,
    github_run: Mutex<Option<github::ResolverRun>>,
}

struct Syncing(Arc<AtomicBool>);

impl Drop for Syncing {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl Tracks {
    pub fn start(
        host: Arc<Host>,
        chat: Arc<Chat>,
        token: String,
        clock: Clock,
    ) -> anyhow::Result<Arc<Self>> {
        let store = TrackStore::open(&host.config.state_dir.join(DATABASE))?;
        Self::with_store(host, chat, store, token, clock)
    }

    pub fn with_store(
        host: Arc<Host>,
        chat: Arc<Chat>,
        store: TrackStore,
        token: String,
        clock: Clock,
    ) -> anyhow::Result<Arc<Self>> {
        let title = host
            .config
            .tracks
            .as_ref()
            .map_or_else(default_title, |tracks| tracks.session_title.clone());
        chat.ensure_system_session(
            &SystemSession {
                id: SESSION.to_owned(),
                title,
            },
            home_chat::model::SessionKind::Watch,
        )
        .map_err(|key| anyhow::anyhow!("tracks: {}", key.as_str()))?;
        let foreign = store.end_foreign_workers()?;
        let interrupted = store
            .starting_workers()?
            .into_iter()
            .map(Unsettled::new)
            .collect();
        let tracks = Self {
            store,
            host,
            chat,
            token: Token::new(token),
            clock,
            delivery: Mutex::new(None),
            syncing: Arc::default(),
            interrupted: Mutex::new(interrupted),
            resolving: tokio::sync::Mutex::new(()),
            github_run: Mutex::new(None),
        };
        tracks.lose_foreign(&foreign);
        Ok(Arc::new(tracks))
    }

    pub fn set_delivery(&self, delivery: Arc<dyn Delivery>) {
        *self.delivery.lock().unwrap_or_else(PoisonError::into_inner) = Some(delivery);
    }

    #[must_use]
    pub fn delivery(&self) -> Option<Arc<dyn Delivery>> {
        self.delivery
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn now(&self) -> i64 {
        (self.clock)()
    }

    #[must_use]
    pub fn card_actions(&self, track: &Track) -> Vec<(String, String)> {
        let mut actions = if track.status == TrackStatus::Done {
            Vec::new()
        } else {
            Self::actions(track)
        };
        actions.extend(self.worker_actions(track));
        actions
    }

    #[must_use]
    pub fn actions(track: &Track) -> Vec<(String, String)> {
        let mut actions = Vec::new();
        if track.open_reply().is_some() {
            actions.extend(watch::reply_buttons());
        }
        actions.extend(
            [
                (REFRESH_ACTION, text::REFRESH_LABEL),
                (CLOSE_ACTION, text::CLOSE_LABEL),
            ]
            .map(|(id, label)| (id.to_owned(), label.to_owned())),
        );
        if track.can_propose() {
            actions.push((PROPOSE_ACTION.to_owned(), text::PROPOSE_LABEL.to_owned()));
        }
        actions
    }

    pub async fn show(&self, track: &Track, reply_to: Option<i64>) -> Option<i64> {
        let now = self.now();
        let actions = self.card_actions(track);
        let worker_line = self.worker_line(track);
        let mut text = card_text(track, now);
        let mut view = card_view(track, now, &actions);
        if let Some(line) = worker_line {
            text.push_str("\n\n");
            text.push_str(&crate::markup::italic(&line));
            view.state_note = Some(line);
        }
        let card = Card {
            watch: SERVER.to_owned(),
            key: track.id.clone(),
            text,
            view,
            actions,
            reply_to,
            chat: None,
        };
        let message = crate::cards::publish(
            &self.host,
            &self.chat,
            self.delivery(),
            SESSION,
            &card,
            false,
        )
        .await?;
        if let Err(error) = self.store.bind_card(message, &track.id) {
            eprintln!(
                "{}",
                json!({ "event": "track_card_not_bound", "track": track.id, "error": error.to_string() })
            );
        }
        Some(message)
    }

    #[must_use]
    pub fn summary(&self) -> String {
        summary_text(&self.store.list(false).unwrap_or_default())
    }

    #[must_use]
    pub fn header(&self) -> SessionHeader {
        let open = self.store.list(false).unwrap_or_default();
        let counts = TrackStatus::OPEN
            .into_iter()
            .map(|status| StatusCount {
                status: status.as_str().to_owned(),
                label: status_label(status).to_owned(),
                count: open.iter().filter(|track| track.status == status).count(),
            })
            .collect();
        SessionHeader {
            session_id: SESSION.to_owned(),
            kind: HeaderKind::Tracks,
            title: self
                .chat
                .session(SESSION)
                .ok()
                .and_then(|session| session.title)
                .unwrap_or_default(),
            running: self.syncing.load(Ordering::SeqCst),
            counts,
            actions: vec![HeaderAction {
                kind: HeaderActionKind::Sync,
                label: text::SYNC_LABEL.to_owned(),
                watch_id: None,
                command: Some(SYNC_COMMAND.to_owned()),
            }],
            ..SessionHeader::default()
        }
    }

    pub fn publish_header(&self) {
        self.chat.publish_header(self.header());
    }

    fn begin_sync(&self) -> Option<Syncing> {
        let idle = !self.syncing.swap(true, Ordering::SeqCst);
        idle.then(|| Syncing(Arc::clone(&self.syncing)))
    }

    pub async fn sync(&self) -> Option<usize> {
        let syncing = self.begin_sync()?;
        Some(self.sync_reserved(syncing).await)
    }

    #[must_use]
    pub fn start_sync(self: &Arc<Self>) -> bool {
        let Some(syncing) = self.begin_sync() else {
            return false;
        };
        let tracks = Arc::clone(self);
        tokio::spawn(async move { tracks.sync_reserved(syncing).await });
        true
    }

    async fn sync_reserved(&self, syncing: Syncing) -> usize {
        self.publish_header();
        self.resolve_github().await;
        let notice = self
            .refresh_sources()
            .await
            .err()
            .map(|reason| fill(text::SOURCES_UNCHECKED_TEXT, &[("reason", reason.trim())]));
        let shown = self.sync_cards(notice).await;
        drop(syncing);
        self.publish_header();
        shown
    }

    async fn refresh_sources(&self) -> Result<(), String> {
        let Some(id) = self
            .host
            .config
            .tracks
            .as_ref()
            .and_then(|tracks| tracks.refresh_watch.clone())
        else {
            return Ok(());
        };
        let watches = self
            .host
            .watches
            .get()
            .cloned()
            .ok_or_else(|| fill(watch::text::UNKNOWN_TEXT, &[("id", &id)]))?;
        watches.refresh(&id).await
    }

    async fn sync_cards(&self, notice: Option<String>) -> usize {
        let open = self.store.list(false).unwrap_or_default();
        let mut summary = summary_text(&open);
        if let Some(notice) = notice {
            summary.push_str("\n\n");
            summary.push_str(&crate::markup::italic(&notice));
        }
        if open.len() > CARDS_SHOWN {
            summary.push_str("\n\n");
            summary.push_str(&crate::markup::italic(&fill(
                text::MORE_TEXT,
                &[
                    ("count", &(open.len() - CARDS_SHOWN).to_string()),
                    ("shown", &CARDS_SHOWN.to_string()),
                ],
            )));
        }
        let _posted = self.chat.post(SESSION, &summary);
        if let Some(delivery) = self.delivery() {
            let card = Card {
                watch: SERVER.to_owned(),
                key: String::new(),
                text: summary,
                actions: Vec::new(),
                reply_to: None,
                view: home_chat::model::Card::default(),
                chat: None,
            };
            let _sent = delivery.card(&card).await;
        }
        let mut shown = 0;
        for track in open.iter().take(CARDS_SHOWN) {
            if self.show(track, None).await.is_some() {
                shown += 1;
            }
        }
        shown
    }

    #[must_use]
    pub fn owns(&self, message: i64) -> bool {
        self.store.card(message).is_some()
    }

    pub(crate) fn card_track(&self, message: i64) -> Option<Track> {
        self.store
            .card(message)
            .and_then(|id| self.store.get(&id).ok())
    }

    fn turn(&self, label: &str, prompt: &str, track: &Track) -> WatchTurn {
        WatchTurn {
            session: SESSION.to_owned(),
            label: label.to_owned(),
            text: format!(
                "{}\n\n{}\n{}",
                prompt.trim(),
                text::TRACK_HEADER,
                track_context(track)
            ),
            shown: Some(label.to_owned()).filter(|label| !label.trim().is_empty()),
            channel: None,
        }
    }

    #[must_use]
    pub fn press(&self, message: i64, action: &str) -> Option<Pressed> {
        let track = self.card_track(message)?;
        let now = self.now();
        match action {
            REFRESH_ACTION => Some(Pressed::Turn(self.turn(
                text::REFRESH_LABEL,
                text::REFRESH_PROMPT,
                &track,
            ))),
            PROPOSE_ACTION => Some(Pressed::Turn(self.turn(
                text::PROPOSE_LABEL,
                text::PROPOSE_PROMPT,
                &track,
            ))),
            CLOSE_ACTION => {
                let closed = self.store.close(&track.id, None, now).ok()?;
                let actions = self.worker_actions(&closed);
                if !actions.is_empty() {
                    return Some(Pressed::Swap {
                        actions,
                        note: Some(fill(text::CLOSED_WITH_WORKER_TEXT, &[("id", &track.id)])),
                    });
                }
                Some(Pressed::Notice(fill(
                    text::CLOSED_TEXT,
                    &[("id", &track.id)],
                )))
            }
            SEND_ACTION => {
                let Some(reply) = track.open_reply().map(TrackReply::reply) else {
                    return Some(Pressed::Notice(watch::text::CLOSED_REPLY_TEXT.to_owned()));
                };
                self.store
                    .set_reply_state(&track.id, ReplyState::Sent, now)
                    .ok()??;
                Some(Pressed::Turn(WatchTurn {
                    session: SESSION.to_owned(),
                    label: watch::text::SEND_LABEL_STARTED.to_owned(),
                    text: watch::send_turn_text(&reply),
                    shown: Some(watch::text::SEND_LABEL_STARTED.to_owned()),
                    channel: Some(REPLY_CHANNEL.to_owned()),
                }))
            }
            SKIP_ACTION => {
                let skipped = self
                    .store
                    .set_reply_state(&track.id, ReplyState::Skipped, now)
                    .ok()?;
                Some(Pressed::Notice(
                    if skipped.is_some() {
                        watch::text::SKIPPED_TEXT
                    } else {
                        watch::text::CLOSED_REPLY_TEXT
                    }
                    .to_owned(),
                ))
            }
            action if ACTIONS.contains(&action) => Some(self.press_worker(&track, action)),
            EDIT_ACTION => Some(if track.open_reply().is_some() {
                Pressed::Edit
            } else {
                Pressed::Notice(watch::text::CLOSED_REPLY_TEXT.to_owned())
            }),
            _ => None,
        }
    }

    pub fn reopen_reply(&self, card: i64) -> bool {
        self.store
            .card(card)
            .is_some_and(|id| self.store.reopen_reply(&id, self.now()).is_ok())
    }

    pub fn begin_edit(&self, card: i64, prompt: i64) -> bool {
        self.owns(card) && self.store.begin_edit(card, prompt).is_ok()
    }

    pub async fn replace_draft(&self, message: i64, draft: &str) -> bool {
        let Some(card) = self.store.edit_card(message) else {
            return false;
        };
        let Ok(Some(_)) = self.store.take_edit(message) else {
            return false;
        };
        self.edit_draft(card, draft).await
    }

    pub async fn edit_draft(&self, card: i64, draft: &str) -> bool {
        let Some(id) = self.store.card(card) else {
            return false;
        };
        let Ok(Some(track)) = self.store.set_draft(&id, draft, self.now()) else {
            return false;
        };
        self.show(&track, Some(card)).await;
        crate::cards::settle(&self.host, &self.chat, self.delivery(), card, |view| {
            view.without(&crate::cards::REPLY_ACTIONS)
                .noted(watch::text::DRAFT_UPDATED_MARK)
        })
        .await;
        true
    }

    #[must_use]
    pub fn reply_turn(&self, message: i64, owner_text: &str) -> Option<WatchTurn> {
        let track = self.card_track(message)?;
        let mut turn = self.turn("", text::REPLY_CONTEXT, &track);
        turn.text = format!("{}\n\n{} {owner_text}", turn.text, text::OWNER_HEADER);
        Some(turn)
    }

    pub async fn absorb(&self, source: &str, item: &Item) -> bool {
        let Ok(Some(track)) = self.store.find_open_by_source(&item.key) else {
            return false;
        };
        let title = if item.title.trim().is_empty() {
            item.key.as_str()
        } else {
            item.title.trim()
        };
        let request = Upsert {
            id: Some(track.id.clone()),
            note: Some(fill(
                text::ABSORBED_NOTE,
                &[("source", source), ("title", title)],
            )),
            reply: item.reply.clone().map(Some),
            ..Upsert::default()
        };
        match self.store.upsert(request, self.now()) {
            Ok(upserted) => {
                if upserted.reply_proposed {
                    self.show(&upserted.track, None).await;
                }
                true
            }
            Err(_) => false,
        }
    }

    pub async fn promote(&self, source: &str, item: &Item) -> Option<String> {
        let title = if item.title.trim().is_empty() {
            item.key.clone()
        } else {
            item.title.trim().to_owned()
        };
        let next_step = [item.verdict.trim(), item.summary.trim()]
            .into_iter()
            .find(|text| !text.is_empty())
            .map(str::to_owned);
        let request = Upsert {
            title: Some(title),
            next_step,
            links: Some(item.links.clone()),
            sources: vec![item.key.clone()],
            note: Some(fill(text::PROMOTED_NOTE, &[("source", source)])),
            reply: item.reply.clone().map(Some),
            ..Upsert::default()
        };
        let upserted = self.store.upsert(request, self.now()).ok()?;
        self.show(&upserted.track, None).await;
        Some(fill(text::PROMOTED_TEXT, &[("id", &upserted.track.id)]))
    }
}
