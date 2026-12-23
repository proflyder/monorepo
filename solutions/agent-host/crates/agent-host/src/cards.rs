use std::sync::Arc;

use home_chat::Chat;
use home_chat::model::{
    ActionStyle, Card as View, CardAction, CardLink, CardState, ErrorKey, Message, SendRequest,
    SendResponse,
};
use serde_json::json;

use crate::host::Host;
use crate::outcomes::Write;
use crate::store::QueuedTurn;
use crate::telegram::fill;
use crate::tracks::{self, Tracks};
use crate::watch::{
    self, Card, Delivery, EDIT_ACTION, PROMOTE_ACTION, Pressed, SEND_ACTION, SKIP_ACTION,
    WatchTurn, Watches, text,
};

const CHAT_OF: &str = "card.chat.";
const KEY_OF: &str = "card.key.";
const LAST_LOCAL: &str = "card.local";
const REMOTE_OF: &str = "card.remote.";
const REMOTE_KEY: &str = "card.remote-key.";
const CLIENT_PREFIX: &str = "card-";
const FAILURE_REASON_CHARS: usize = 200;
const SENDING_OF: &str = "card.sending.";

pub const REPLY_ACTIONS: [&str; 3] = [SEND_ACTION, EDIT_ACTION, SKIP_ACTION];
pub const BUILTIN_ACTIONS: [&str; 13] = [
    SEND_ACTION,
    EDIT_ACTION,
    SKIP_ACTION,
    PROMOTE_ACTION,
    tracks::REFRESH_ACTION,
    tracks::CLOSE_ACTION,
    tracks::PROPOSE_ACTION,
    tracks::WORKER_ACTION,
    tracks::WORKER_START_ACTION,
    tracks::WORKER_COMMENT_ACTION,
    tracks::WORKER_CANCEL_ACTION,
    tracks::WORKER_ANSWER_ACTION,
    tracks::WORKER_STOP_ACTION,
];

#[must_use]
pub fn style_of(id: &str) -> ActionStyle {
    match id {
        SEND_ACTION | tracks::WORKER_START_ACTION => ActionStyle::Primary,
        tracks::CLOSE_ACTION | tracks::WORKER_STOP_ACTION => ActionStyle::Danger,
        _ => ActionStyle::Secondary,
    }
}

#[must_use]
pub fn confirm_of(id: &str) -> Option<String> {
    match id {
        SEND_ACTION => Some(text::SEND_CONFIRM_TEXT.to_owned()),
        tracks::CLOSE_ACTION => Some(tracks::text::CLOSE_CONFIRM_TEXT.to_owned()),
        tracks::WORKER_STOP_ACTION => Some(tracks::text::WORKER_STOP_CONFIRM_TEXT.to_owned()),
        _ => None,
    }
}

#[must_use]
pub fn actions_of(pairs: &[(String, String)]) -> Vec<CardAction> {
    pairs
        .iter()
        .map(|(id, label)| CardAction {
            id: id.clone(),
            label: label.clone(),
            style: style_of(id),
            confirm: confirm_of(id),
        })
        .collect()
}

#[must_use]
pub fn links_of(links: &[watch::Link]) -> Vec<CardLink> {
    links
        .iter()
        .filter(|link| crate::markup::is_link_url(link.url.trim()))
        .map(|link| CardLink {
            label: link.label.trim().to_owned(),
            url: link.url.trim().to_owned(),
        })
        .collect()
}

#[must_use]
pub fn pairs_of(view: &View) -> Vec<(String, String)> {
    if !view.state.is_open() {
        return Vec::new();
    }
    view.actions
        .iter()
        .map(|action| (action.id.clone(), action.label.clone()))
        .collect()
}

#[must_use]
pub fn telegram_text(text: &str, view: &View) -> String {
    view.state_note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .map_or_else(
            || text.to_owned(),
            |note| format!("{}\n\n{}", text.trim_end(), crate::markup::italic(note)),
        )
}

pub fn link(host: &Host, key: i64, message: &str) {
    let stored = host
        .store
        .set_setting(&format!("{CHAT_OF}{key}"), message)
        .and_then(|()| {
            host.store
                .set_setting(&format!("{KEY_OF}{message}"), &key.to_string())
        });
    if let Err(error) = stored {
        eprintln!(
            "{}",
            json!({ "event": "card_not_linked", "key": key, "error": error.to_string() })
        );
    }
}

#[must_use]
pub fn message_of(host: &Host, key: i64) -> Option<String> {
    host.store
        .setting(&format!("{CHAT_OF}{key}"))
        .ok()
        .flatten()
}

#[must_use]
pub fn key_of(host: &Host, message: &str) -> Option<i64> {
    host.store
        .setting(&format!("{KEY_OF}{message}"))
        .ok()
        .flatten()
        .and_then(|raw| raw.parse().ok())
}

fn local_key(host: &Host) -> i64 {
    let last: i64 = host
        .store
        .setting(LAST_LOCAL)
        .ok()
        .flatten()
        .and_then(|raw| raw.parse().ok())
        .unwrap_or_default();
    let next = last.min(0) - 1;
    let _stored = host.store.set_setting(LAST_LOCAL, &next.to_string());
    next
}

pub struct Published {
    pub key: Option<i64>,
    pub fell_back: bool,
}

fn remember_remote(host: &Host, key: i64, chat: i64, message: i64) {
    let stored = host
        .store
        .set_setting(&format!("{REMOTE_OF}{key}"), &format!("{chat}:{message}"))
        .and_then(|()| {
            host.store
                .set_setting(&format!("{REMOTE_KEY}{chat}.{message}"), &key.to_string())
        });
    if let Err(error) = stored {
        eprintln!(
            "{}",
            json!({ "event": "card_not_linked", "key": key, "error": error.to_string() })
        );
    }
}

#[must_use]
pub fn remote_of(host: &Host, key: i64) -> Option<(i64, i64)> {
    let raw = host
        .store
        .setting(&format!("{REMOTE_OF}{key}"))
        .ok()
        .flatten()?;
    let (chat, message) = raw.split_once(':')?;
    Some((chat.parse().ok()?, message.parse().ok()?))
}

#[must_use]
pub fn remote_key(host: &Host, chat: i64, message: i64) -> Option<i64> {
    host.store
        .setting(&format!("{REMOTE_KEY}{chat}.{message}"))
        .ok()
        .flatten()
        .and_then(|raw| raw.parse().ok())
}

pub async fn publish(
    host: &Host,
    chat: &Chat,
    delivery: Option<Arc<dyn Delivery>>,
    session: &str,
    card: &Card,
    notify: bool,
) -> Option<i64> {
    publish_card(host, chat, delivery, session, card, notify)
        .await
        .key
}

pub async fn publish_card(
    host: &Host,
    chat: &Chat,
    delivery: Option<Arc<dyn Delivery>>,
    session: &str,
    card: &Card,
    notify: bool,
) -> Published {
    let posted = chat
        .post_card(session, &card.text, &card.view, notify)
        .inspect_err(|key| {
            eprintln!(
                "{}",
                json!({ "event": "card_not_stored", "source": card.watch, "error": key.as_str() })
            );
        })
        .ok();
    let mut fell_back = false;
    let sent = match (delivery, card.chat) {
        (None, _) => None,
        (Some(delivery), None) => delivery.card(card).await,
        (Some(delivery), Some(remote)) => {
            if let Some(message) = delivery.card(card).await {
                let key = local_key(host);
                remember_remote(host, key, remote, message);
                if let Some(posted) = &posted {
                    link(host, key, &posted.id);
                }
                return Published {
                    key: Some(key),
                    fell_back,
                };
            }
            fell_back = true;
            let owner = Card {
                chat: None,
                ..card.clone()
            };
            delivery.card(&owner).await
        }
    };
    let key = sent.or_else(|| posted.as_ref().map(|_| local_key(host)));
    if let (Some(key), Some(message)) = (key, &posted) {
        link(host, key, &message.id);
    }
    Published { key, fell_back }
}

pub async fn settle(
    host: &Host,
    chat: &Chat,
    delivery: Option<Arc<dyn Delivery>>,
    key: i64,
    change: impl FnOnce(View) -> View,
) -> Option<Message> {
    let id = message_of(host, key)?;
    let message = chat.message(&id).ok()?;
    let view = message.card.clone()?;
    let next = change(view.clone());
    if next == view {
        return Some(message);
    }
    let updated = chat.update_card(&id, None, &next).ok()?;
    match (delivery, remote_of(host, key)) {
        (Some(delivery), Some((remote, message))) => {
            delivery
                .update_in(remote, message, &updated.text, &next)
                .await;
        }
        (Some(delivery), None) if key > 0 => {
            delivery.update(key, &updated.text, &next).await;
        }
        _ => {}
    }
    Some(updated)
}

pub fn send_turn(
    host: &Host,
    chat: &Chat,
    turn: &WatchTurn,
    client_id: &str,
) -> Result<SendResponse, ErrorKey> {
    let shown = turn
        .shown
        .as_deref()
        .map(str::trim)
        .filter(|shown| !shown.is_empty())
        .unwrap_or(&turn.text)
        .to_owned();
    let queued = QueuedTurn {
        prompt: turn.text.clone(),
        channel: turn.channel.clone(),
    };
    host.store
        .queue_turn(client_id, &queued)
        .map_err(|_| ErrorKey::ChatStorageFailed)?;
    let sent = chat.send(&SendRequest {
        client_id: client_id.to_owned(),
        session_id: Some(turn.session.clone()),
        text: shown,
        reply_to: None,
        attachments: Vec::new(),
    });
    if sent.is_err() {
        let _forgotten = host.store.forget_turn(client_id);
    }
    sent
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendResult {
    Sent,
    Failed(String),
    Unknown,
}

#[must_use]
pub fn send_result(outcome: &Result<Message, ErrorKey>, write: Option<Write>) -> SendResult {
    match write {
        Some(Write::Done) => return SendResult::Sent,
        Some(Write::Started) | None => return SendResult::Unknown,
        Some(Write::Failed | Write::None) => {}
    }
    let reason = match outcome {
        Err(key) => key.as_str().to_owned(),
        Ok(message) if message.status == home_chat::model::Status::Failed => {
            message.error.map_or_else(
                || text::NO_ANSWER_REASON.to_owned(),
                |key| key.as_str().to_owned(),
            )
        }
        Ok(message) if message.text.trim().is_empty() => text::NO_ANSWER_REASON.to_owned(),
        Ok(message) => home_chat::store::truncate(message.text.trim(), FAILURE_REASON_CHARS),
    };
    SendResult::Failed(reason)
}

#[must_use]
pub fn after_send(view: View, result: &SendResult) -> View {
    let reason = match result {
        SendResult::Sent => return view.noted(text::SENT_NOTE),
        SendResult::Unknown => return view.noted(text::SEND_UNKNOWN_NOTE),
        SendResult::Failed(reason) => reason,
    };
    let restored = actions_of(&[
        (SEND_ACTION.to_owned(), text::SEND_LABEL.to_owned()),
        (EDIT_ACTION.to_owned(), text::EDIT_LABEL.to_owned()),
    ]);
    let mut view = view.without(&REPLY_ACTIONS).settled(
        CardState::Open,
        Some(fill(text::SEND_FAILED_NOTE, &[("reason", reason)])),
    );
    let at = view
        .actions
        .iter()
        .position(|action| action.id == PROMOTE_ACTION)
        .unwrap_or(view.actions.len());
    view.actions.splice(at..at, restored);
    view
}

#[must_use]
pub fn next_view(view: View, action: &str, pressed: Option<&Pressed>) -> View {
    match pressed {
        None => view.settled(CardState::Expired, Some(text::ACTION_GONE_TEXT.to_owned())),
        Some(Pressed::Edit) => view,
        Some(Pressed::Swap { actions, note }) if action == tracks::CLOSE_ACTION => {
            let mut view = view;
            view.actions = actions_of(actions);
            view.settled(CardState::Open, note.clone())
        }
        Some(Pressed::Swap { actions, note }) => {
            let view = with_worker_actions(view, action, actions);
            let state = if view.actions.is_empty() {
                CardState::Done
            } else {
                CardState::Open
            };
            view.settled(state, note.clone())
        }
        Some(Pressed::Turn(_)) if action == SEND_ACTION => {
            view.without(&REPLY_ACTIONS).noted(text::SENDING_NOTE)
        }
        Some(Pressed::Turn(turn)) => {
            view.noted(fill(text::ACTION_STARTED_TEXT, &[("label", &turn.label)]))
        }
        Some(Pressed::Notice(notice)) if action == tracks::CLOSE_ACTION => {
            view.settled(CardState::Done, Some(notice.clone()))
        }
        Some(Pressed::Notice(notice)) if action == PROMOTE_ACTION => {
            view.without(&[PROMOTE_ACTION]).noted(notice.clone())
        }
        Some(Pressed::Notice(notice)) if REPLY_ACTIONS.contains(&action) => {
            view.without(&REPLY_ACTIONS).noted(notice.clone())
        }
        Some(Pressed::Notice(notice)) => view.noted(notice.clone()),
    }
}

fn with_worker_actions(view: View, pressed: &str, actions: &[(String, String)]) -> View {
    let at = view
        .actions
        .iter()
        .position(|action| action.id == pressed)
        .or_else(|| {
            view.actions
                .iter()
                .position(|action| tracks::worker::ACTIONS.contains(&action.id.as_str()))
        })
        .unwrap_or(view.actions.len());
    let before = view.actions[..at]
        .iter()
        .filter(|action| tracks::worker::ACTIONS.contains(&action.id.as_str()))
        .count();
    let mut view = view;
    view.actions
        .retain(|action| !tracks::worker::ACTIONS.contains(&action.id.as_str()));
    let at = at - before;
    view.actions.splice(at..at, actions_of(actions));
    view
}

pub enum Target<'a> {
    Message(&'a str),
    Telegram(i64),
}

pub struct Pressing {
    pub key: i64,
    pub message: Option<Message>,
    pub pressed: Option<Pressed>,
}

impl Pressing {
    #[must_use]
    pub fn note(&self) -> Option<String> {
        self.message
            .as_ref()
            .and_then(|message| message.card.as_ref())
            .and_then(|card| card.state_note.clone())
    }
}

pub struct Actions {
    host: Arc<Host>,
    chat: Arc<Chat>,
    watches: Option<Arc<Watches>>,
    tracks: Option<Arc<Tracks>>,
}

impl Actions {
    #[must_use]
    pub fn new(host: Arc<Host>, chat: Arc<Chat>) -> Self {
        let watches = host.watches.get().cloned();
        let tracks = host.tracks.get().cloned();
        Self {
            host,
            chat,
            watches,
            tracks,
        }
    }

    #[must_use]
    pub fn with_sources(
        mut self,
        watches: Option<Arc<Watches>>,
        tracks: Option<Arc<Tracks>>,
    ) -> Self {
        self.watches = watches.or(self.watches);
        self.tracks = tracks.or(self.tracks);
        self
    }

    fn watches(&self) -> Option<Arc<Watches>> {
        self.watches.clone()
    }

    fn tracks(&self) -> Option<Arc<Tracks>> {
        self.tracks.clone()
    }

    #[must_use]
    pub fn delivery(&self) -> Option<Arc<dyn Delivery>> {
        self.tracks()
            .and_then(|tracks| tracks.delivery())
            .or_else(|| self.watches().and_then(|watches| watches.delivery()))
    }

    fn on_track(&self, key: i64) -> Option<Arc<Tracks>> {
        self.tracks().filter(|tracks| tracks.owns(key))
    }

    fn known(&self, key: i64, action: &str) -> bool {
        BUILTIN_ACTIONS.contains(&action)
            || self
                .watches()
                .and_then(|watches| watches.card(key))
                .is_some_and(|(watch, _)| watch.action(action).is_some())
    }

    fn resolve(&self, target: &Target<'_>) -> Result<(i64, Option<Message>), ErrorKey> {
        match target {
            Target::Message(id) => {
                let message = self.chat.message(id)?;
                let key = message
                    .card
                    .as_ref()
                    .and_then(|_| key_of(&self.host, id))
                    .ok_or(ErrorKey::ChatCardNotFound)?;
                Ok((key, Some(message)))
            }
            Target::Telegram(key) => Ok((
                *key,
                message_of(&self.host, *key).and_then(|id| self.chat.message(&id).ok()),
            )),
        }
    }

    pub async fn press(
        &self,
        target: Target<'_>,
        action: &str,
        draft: Option<&str>,
    ) -> Result<Pressing, ErrorKey> {
        let (key, message) = self.resolve(&target)?;
        if let Some(view) = message.as_ref().and_then(|message| message.card.as_ref()) {
            let offered = view.action(action).is_some();
            if !offered && !self.known(key, action) {
                return Err(ErrorKey::ChatActionUnknown);
            }
            if !offered || !view.state.is_open() {
                return Ok(Pressing {
                    key,
                    message,
                    pressed: None,
                });
            }
        }
        let pressed = self.dispatch(key, action, draft).await;
        let settled = settle(&self.host, &self.chat, self.delivery(), key, |view| {
            next_view(view, action, pressed.as_ref())
        })
        .await;
        Ok(Pressing {
            key,
            message: settled.or(message),
            pressed,
        })
    }

    async fn dispatch(&self, key: i64, action: &str, draft: Option<&str>) -> Option<Pressed> {
        match (action, draft) {
            (PROMOTE_ACTION, _) => self.promote(key).await.map(Pressed::Notice),
            (action, _)
                if tracks::worker::ACTIONS.contains(&action)
                    && !matches!(action, tracks::WORKER_ACTION | tracks::WORKER_CANCEL_ACTION)
                    && (draft.is_some() || !tracks::worker::TEXT_ACTIONS.contains(&action)) =>
            {
                match self.on_track(key) {
                    Some(tracks) => tracks.worker_press(key, action, draft).await,
                    None => None,
                }
            }
            (EDIT_ACTION, Some(draft)) => self
                .edit_draft(key, draft)
                .await
                .then(|| Pressed::Notice(text::DRAFT_UPDATED_MARK.to_owned())),
            _ => self.on_track(key).map_or_else(
                || {
                    self.watches()
                        .and_then(|watches| watches.press(key, action))
                },
                |tracks| tracks.press(key, action),
            ),
        }
    }

    async fn promote(&self, key: i64) -> Option<String> {
        let (watch, item) = self.watches()?.card(key)?;
        self.tracks()?.promote(&watch.session_title, &item).await
    }

    async fn edit_draft(&self, key: i64, draft: &str) -> bool {
        match self.on_track(key) {
            Some(tracks) => tracks.edit_draft(key, draft).await,
            None => match self.watches() {
                Some(watches) => watches.edit_draft(key, draft).await,
                None => false,
            },
        }
    }

    pub fn begin_edit(&self, key: i64, prompt: i64, action: &str) -> bool {
        if tracks::worker::TEXT_ACTIONS.contains(&action) {
            return self
                .on_track(key)
                .is_some_and(|tracks| tracks.begin_worker_prompt(key, prompt, action));
        }
        self.on_track(key).map_or_else(
            || {
                self.watches()
                    .is_some_and(|watches| watches.begin_edit(key, prompt))
            },
            |tracks| tracks.begin_edit(key, prompt),
        )
    }

    pub fn follow_send(&self, key: i64, reply_id: String) {
        let sending = format!("{SENDING_OF}{reply_id}");
        if let Err(error) = self.host.store.set_setting(&sending, &key.to_string()) {
            eprintln!(
                "{}",
                json!({ "event": "send_not_recorded", "key": key, "error": error.to_string() })
            );
        }
        let host = Arc::clone(&self.host);
        let chat = Arc::clone(&self.chat);
        let delivery = self.delivery();
        let watches = self.watches();
        let tracks = self.on_track(key);
        let events = chat.subscribe();
        tokio::spawn(async move {
            let settled = chat
                .message(&reply_id)
                .ok()
                .filter(|message| message.status.is_final());
            let outcome = match settled {
                Some(message) => Ok(message),
                None => chat.follow(events, &reply_id, |_| {}).await,
            };
            let write = host.outcomes.of(&reply_id).map(|outcome| outcome.write);
            let result = send_result(&outcome, write);
            if matches!(result, SendResult::Failed(_)) {
                let reopened = tracks.map_or_else(
                    || watches.is_some_and(|watches| watches.reopen_reply(key)),
                    |tracks| tracks.reopen_reply(key),
                );
                if !reopened {
                    eprintln!("{}", json!({ "event": "reply_not_reopened", "key": key }));
                }
            }
            settle(&host, &chat, delivery, key, |view| {
                after_send(view, &result)
            })
            .await;
            let _forgotten = host.store.delete_setting(&sending);
        });
    }

    pub fn resume_sends(&self) {
        let unfinished = self.host.store.settings(SENDING_OF).unwrap_or_default();
        for (setting, key) in unfinished {
            if let Ok(key) = key.parse() {
                self.follow_send(key, setting[SENDING_OF.len()..].to_owned());
            }
        }
    }

    pub fn start_turn(&self, turn: &WatchTurn) -> Result<Message, ErrorKey> {
        let client_id = format!(
            "{CLIENT_PREFIX}{}",
            home_chat::random_id().trim_start_matches("m_")
        );
        send_turn(&self.host, &self.chat, turn, &client_id).map(|sent| sent.reply)
    }
}
