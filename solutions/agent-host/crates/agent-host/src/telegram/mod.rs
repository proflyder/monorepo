mod client;
pub mod text;

use std::sync::Arc;
use std::time::Duration;

use home_chat::Chat;
use home_chat::model::{ErrorKey, Message, SendRequest, SendResponse, Session};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub use client::{TelegramClient, TelegramError};

use crate::FailureKind;
use crate::cards::Pressing;
use crate::conversations::{key_failure, settled};
use crate::host::Host;
use crate::login::{AuthAlert, FlowOutput, LoginFlow};
use crate::runner::QuotedMessage;
use crate::store::Store;
use crate::watch::Pressed;

const OFFSET_KEY: &str = "telegram.offset";
const CHOICE_PREFIX: &str = "chat:";
pub const ACTION_PREFIX: &str = "watch:";
pub const SUGGESTION_PREFIX: &str = "say:";
const CALLBACK_DATA_BYTES: usize = 64;
const ACTIONS_PER_ROW: usize = 2;
const RETRY_DELAY: Duration = Duration::from_secs(5);
const FINAL_RETRY_DELAY: Duration = Duration::from_secs(1);
const TYPING_INTERVAL: Duration = Duration::from_secs(4);
const CHOICES_SHOWN: usize = 20;
const QUOTE_CHARS: usize = 1500;

pub const HELP_TEXT: &str = "Напишите сообщение, чтобы поговорить с ассистентом.";
pub const VOICE_TEXT: &str = "Voice messages are not supported yet. Please send text.";
pub const UNSUPPORTED_TEXT: &str = "Only text messages are supported for now.";
pub const NEW_TEXT: &str = "Started a new chat.";
pub const CHATS_TEXT: &str = "Chats (the active one is marked):";
pub const NO_CHATS_TEXT: &str = "No chats yet. Send a message to start one.";
pub const SWITCHED_TEXT: &str = "Active chat:";
pub const MISSING_CHAT_TEXT: &str = "That chat no longer exists.";
pub const CANCELLED_TEXT: &str = "Cancelling the current answer.";
pub const IDLE_TEXT: &str = "Nothing to cancel.";
pub const EMPTY_TEXT: &str = "(empty reply)";
pub const UNTITLED_TEXT: &str = "New chat";
pub const ACTIVE_MARK: &str = "• ";
pub const LOGIN_TEXT: &str = "Ассистенту нужен вход в CLI. Отправьте /login.";
pub const LOGIN_COMMAND_TEXT: &str = "Вход CLI или MCP-сервера";
pub const AUTH_CLI_ALERT_TEXT: &str =
    "CLI ассистента требует входа. Отправьте /login, чтобы войти.";
pub const AUTH_MCP_ALERT_TEXT: &str =
    "MCP-сервер {server} требует входа. Отправьте /login {server}.";
pub const LOGIN_HINT_TEXT: &str = "{target}: вход возможен только через браузер на машине с CLI. Войдите через mise run assistant:cli {instance}.";
pub const LOGIN_UNKNOWN_TEXT: &str =
    "Неизвестная цель входа: {target}. /login — вход CLI, /login <сервер> — вход MCP-сервера.";
pub const LOGIN_STARTED_TEXT: &str = "Запускаю вход. Ссылка и код придут следующими сообщениями; код подтверждения пришлите ответным сообщением.";
pub const LOGIN_BUSY_TEXT: &str = "Вход уже идёт: пришлите код или дождитесь окончания.";
pub const LOGIN_ANSWER_TEXT: &str = "Код передан CLI.";
pub const LOGIN_DONE_TEXT: &str = "Вход выполнен.";
pub const LOGIN_FAILED_TEXT: &str =
    "Вход не выполнен. Повторите /login или войдите через mise run assistant:login {instance}.";
pub const LOGIN_START_FAILED_TEXT: &str = "Не удалось запустить вход:";
pub const CLI_TARGET_TEXT: &str = "CLI";
const LOGIN_OUTPUT_SETTLE: Duration = Duration::from_millis(700);

pub const NEW_COMMAND_TEXT: &str = "Новый чат";
pub const CHATS_COMMAND_TEXT: &str = "Список чатов и выбор активного";
pub const CANCEL_COMMAND_TEXT: &str = "Остановить текущий ответ";
pub const CLEARED_SCOPES: [&str; 3] = ["default", "all_private_chats", "all_group_chats"];
pub const MENU_SCOPES: [&str; 2] = ["default", "all_private_chats"];

pub const COMMAND_FAILED_TEXT: &str = "Команда не выполнена:";
pub const COMMAND_BUSY_TEXT: &str =
    "Дождитесь окончания текущего ответа или отмените его: /cancel.";

#[must_use]
pub fn menu_commands(
    runner_commands: &[(String, String)],
    skill_commands: &[(String, String)],
) -> Vec<(String, String)> {
    let mut menu: Vec<(String, String)> = [
        ("new", NEW_COMMAND_TEXT),
        ("chats", CHATS_COMMAND_TEXT),
        ("cancel", CANCEL_COMMAND_TEXT),
        ("login", LOGIN_COMMAND_TEXT),
    ]
    .into_iter()
    .map(|(command, description)| (command.to_owned(), description.to_owned()))
    .collect();
    for entry in runner_commands.iter().chain(skill_commands) {
        let taken =
            command_of(&entry.0).is_some() || menu.iter().any(|(command, _)| *command == entry.0);
        if !taken {
            menu.push(entry.clone());
        }
    }
    menu
}

#[must_use]
pub fn help_text(menu: &[(String, String)]) -> String {
    menu.iter()
        .fold(HELP_TEXT.to_owned(), |text, (name, description)| {
            format!("{text}\n/{name} — {description}")
        })
}

#[must_use]
pub fn split_command(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('/')?;
    let (head, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let name = head.split('@').next().unwrap_or_default();
    (!name.is_empty()).then(|| (name, args.trim()))
}

pub struct BotOptions {
    pub owner: i64,
    pub channel: String,
    pub commands: Vec<(String, String)>,
    pub runner_commands: Vec<String>,
    pub quote_context: bool,
    pub poll_timeout: Duration,
    pub edit_interval: Duration,
}

pub struct TelegramBot {
    client: Arc<TelegramClient>,
    host: Arc<Host>,
    chat: Arc<Chat>,
    options: Arc<BotOptions>,
    flow: Arc<std::sync::Mutex<Option<Arc<LoginFlow>>>>,
    watches: Option<Arc<crate::watch::Watches>>,
    tracks: Option<Arc<crate::tracks::Tracks>>,
}

enum LoginTarget {
    Cli(Vec<Vec<String>>),
    Mcp(String, Vec<Vec<String>>),
    Hint(String),
    Unknown(String),
}

#[must_use]
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    values
        .iter()
        .fold(template.to_owned(), |text, (key, value)| {
            text.replace(&format!("{{{key}}}"), value)
        })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Inbound {
    Ignore,
    LeaveChat(i64),
    Reply {
        chat: i64,
        text: &'static str,
    },
    Command {
        chat: i64,
        command: Command,
    },
    Choice {
        chat: i64,
        callback: String,
        session: String,
    },
    Action {
        chat: i64,
        callback: String,
        message: i64,
        action: String,
    },
    Suggestion {
        chat: i64,
        callback: String,
        message: i64,
        text: String,
    },
    Text {
        chat: i64,
        message: i64,
        text: String,
        quoted: Option<QuotedMessage>,
        reply_to: Option<i64>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    New,
    Chats,
    Cancel,
    Login(String),
    Watch(String),
    Run(String),
    Sync,
}

#[must_use]
pub fn classify(update: &Value, owner: i64) -> Inbound {
    classify_with(update, owner, &[])
}

#[must_use]
pub fn classify_with(update: &Value, owner: i64, card_chats: &[i64]) -> Inbound {
    if update["callback_query"].is_object() {
        return classify_choice(&update["callback_query"], owner, card_chats);
    }
    let message = &update["message"];
    if !message.is_object() {
        return Inbound::Ignore;
    }
    let chat = message["chat"]["id"].as_i64().unwrap_or_default();
    if message["chat"]["type"].as_str() != Some("private") {
        return Inbound::LeaveChat(chat);
    }
    if message["from"]["id"].as_i64() != Some(owner)
        || chat != owner
        || message["from"]["is_bot"].as_bool() == Some(true)
    {
        return Inbound::Ignore;
    }
    if ["voice", "audio", "video_note"]
        .iter()
        .any(|kind| message.get(*kind).is_some())
    {
        return Inbound::Reply {
            chat,
            text: VOICE_TEXT,
        };
    }
    let Some(text) = message["text"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    else {
        return Inbound::Reply {
            chat,
            text: UNSUPPORTED_TEXT,
        };
    };
    if let Some(command) = text.strip_prefix('/').and_then(command_of) {
        return Inbound::Command { chat, command };
    }
    Inbound::Text {
        chat,
        message: message["message_id"].as_i64().unwrap_or_default(),
        text: text.to_owned(),
        quoted: quoted_of(&message["reply_to_message"]),
        reply_to: message["reply_to_message"]["message_id"].as_i64(),
    }
}

fn classify_choice(query: &Value, owner: i64, card_chats: &[i64]) -> Inbound {
    let chat = query["message"]["chat"]["id"].as_i64().unwrap_or_default();
    let by_owner = query["from"]["id"].as_i64() == Some(owner);
    let owned = by_owner && chat == owner;
    let action = query["data"]
        .as_str()
        .and_then(|data| data.strip_prefix(ACTION_PREFIX));
    if let (true, Some(action), Some(callback), Some(message)) = (
        owned || (by_owner && card_chats.contains(&chat)),
        action,
        query["id"].as_str(),
        query["message"]["message_id"].as_i64(),
    ) {
        return Inbound::Action {
            chat,
            callback: callback.to_owned(),
            message,
            action: action.to_owned(),
        };
    }
    let suggestion = query["data"]
        .as_str()
        .and_then(|data| data.strip_prefix(SUGGESTION_PREFIX));
    if let (true, Some(text), Some(callback), Some(message)) = (
        owned,
        suggestion,
        query["id"].as_str(),
        query["message"]["message_id"].as_i64(),
    ) {
        return Inbound::Suggestion {
            chat,
            callback: callback.to_owned(),
            message,
            text: text.to_owned(),
        };
    }
    let session = query["data"]
        .as_str()
        .and_then(|data| data.strip_prefix(CHOICE_PREFIX));
    match (owned, session, query["id"].as_str()) {
        (true, Some(session), Some(callback)) => Inbound::Choice {
            chat,
            callback: callback.to_owned(),
            session: session.to_owned(),
        },
        _ => Inbound::Ignore,
    }
}

fn command_of(command: &str) -> Option<Command> {
    let name = command.split_whitespace().next().unwrap_or_default();
    match name.split('@').next().unwrap_or_default() {
        "start" | "help" => Some(Command::Help),
        "new" => Some(Command::New),
        "chats" => Some(Command::Chats),
        "cancel" => Some(Command::Cancel),
        "login" => Some(Command::Login(
            command
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_owned(),
        )),
        "sync" => Some(Command::Sync),
        "run" => Some(Command::Run(
            command
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_owned(),
        )),
        "watch" => Some(Command::Watch(
            command
                .split_whitespace()
                .skip(1)
                .collect::<Vec<_>>()
                .join(" "),
        )),
        _ => None,
    }
}

#[must_use]
pub fn action_keyboard(actions: &[(String, String)]) -> Value {
    let rows: Vec<Value> = actions
        .chunks(ACTIONS_PER_ROW)
        .map(|row| {
            Value::Array(
                row.iter()
                    .map(|(id, label)| json!({ "text": label, "callback_data": format!("{ACTION_PREFIX}{id}") }))
                    .collect(),
            )
        })
        .collect();
    Value::Array(rows)
}

pub struct TelegramDelivery {
    client: Arc<TelegramClient>,
    owner: i64,
}

impl TelegramDelivery {
    #[must_use]
    pub const fn new(client: Arc<TelegramClient>, owner: i64) -> Self {
        Self { client, owner }
    }
}

impl crate::watch::Delivery for TelegramDelivery {
    fn card<'a>(
        &'a self,
        card: &'a crate::watch::Card,
    ) -> crate::runner::BoxFuture<'a, Option<i64>> {
        Box::pin(async move {
            let keyboard = action_keyboard(&card.actions);
            let none = Value::Array(Vec::new());
            let parts = crate::markup::split_for_telegram(&card.text, text::MESSAGE_LIMIT);
            let last = parts.len().saturating_sub(1);
            let mut sent = None;
            for (index, part) in parts.iter().enumerate() {
                let buttons = if index == last { &keyboard } else { &none };
                let reply_to = card
                    .reply_to
                    .filter(|id| index == 0 && *id > 0 && card.chat.is_none());
                match self
                    .client
                    .send_rich(card.chat.unwrap_or(self.owner), part, buttons, reply_to)
                    .await
                {
                    Ok(id) => sent = Some(id),
                    Err(error) => {
                        eprintln!(
                            "{}",
                            json!({ "event": "watch_card_not_sent", "watch": card.watch, "error": error.to_string() })
                        );
                        return None;
                    }
                }
            }
            sent
        })
    }

    fn update<'a>(
        &'a self,
        message: i64,
        text: &'a str,
        view: &'a home_chat::model::Card,
    ) -> crate::runner::BoxFuture<'a, bool> {
        self.update_in(self.owner, message, text, view)
    }

    fn check<'a>(
        &'a self,
        chat: &'a crate::watch::ChatRef,
    ) -> crate::runner::BoxFuture<'a, Result<i64, String>> {
        Box::pin(async move {
            self.client
                .get_chat(&chat.chat_id())
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn update_in<'a>(
        &'a self,
        chat: i64,
        message: i64,
        text: &'a str,
        view: &'a home_chat::model::Card,
    ) -> crate::runner::BoxFuture<'a, bool> {
        Box::pin(async move {
            let keyboard = action_keyboard(&crate::cards::pairs_of(view));
            let shown = crate::cards::telegram_text(text, view);
            let parts = crate::markup::split_for_telegram(&shown, text::MESSAGE_LIMIT);
            let edited = match parts.as_slice() {
                [part] => self.client.edit_rich(chat, message, part, &keyboard).await,
                _ => self.client.edit_keyboard(chat, message, &keyboard).await,
            };
            if let Err(error) = &edited {
                eprintln!(
                    "{}",
                    json!({ "event": "card_not_updated", "message": message, "error": error.to_string() })
                );
            }
            edited.is_ok()
        })
    }

    fn escalate<'a>(&'a self, text: &'a str) -> crate::runner::BoxFuture<'a, ()> {
        Box::pin(async move {
            for part in text::split(text, text::MESSAGE_LIMIT) {
                if let Err(error) = self.client.send_message(self.owner, &part, None).await {
                    eprintln!("agent-host: watch escalation failed: {error}");
                }
            }
        })
    }
}

fn quoted_of(reply: &Value) -> Option<QuotedMessage> {
    reply["text"]
        .as_str()
        .or_else(|| reply["caption"].as_str())
        .map(|quoted| QuotedMessage {
            author: reply["from"]["username"]
                .as_str()
                .or_else(|| reply["from"]["first_name"].as_str())
                .map(str::to_owned),
            text: quoted.to_owned(),
        })
}

#[must_use]
pub fn active_key(chat: i64) -> String {
    format!("telegram.active.{chat}")
}

#[must_use]
pub fn choices(sessions: &[Session], active: Option<&str>) -> Value {
    let rows: Vec<Value> = sessions
        .iter()
        .take(CHOICES_SHOWN)
        .map(|session| {
            let title = session.title.as_deref().unwrap_or(UNTITLED_TEXT);
            let mark = if Some(session.id.as_str()) == active { ACTIVE_MARK } else { "" };
            json!([{ "text": format!("{mark}{title}"), "callback_data": format!("{CHOICE_PREFIX}{}", session.id) }])
        })
        .collect();
    Value::Array(rows)
}

fn with_quote(text: String, quoted: Option<QuotedMessage>) -> String {
    let Some(quoted) = quoted else {
        return text;
    };
    let author = quoted.author.unwrap_or_default();
    let excerpt = home_chat::store::truncate(&quoted.text, QUOTE_CHARS);
    format!("[Reply to {author}: «{excerpt}»]\n{text}")
}

impl TelegramBot {
    #[must_use]
    pub fn new(
        client: TelegramClient,
        host: Arc<Host>,
        chat: Arc<Chat>,
        options: BotOptions,
    ) -> Self {
        Self {
            client: Arc::new(client),
            host,
            chat,
            options: Arc::new(options),
            flow: Arc::default(),
            watches: None,
            tracks: None,
        }
    }

    #[must_use]
    pub fn with_tracks(mut self, tracks: Arc<crate::tracks::Tracks>) -> Self {
        self.tracks = Some(tracks);
        self
    }

    #[must_use]
    pub fn with_watches(mut self, watches: Arc<crate::watch::Watches>) -> Self {
        self.watches = Some(watches);
        self
    }

    #[must_use]
    pub fn client(&self) -> Arc<TelegramClient> {
        Arc::clone(&self.client)
    }

    fn login_flow(&self) -> Option<Arc<LoginFlow>> {
        self.flow
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn login_target(&self, target: &str) -> LoginTarget {
        let config = &self.host.config;
        let instance = config.instance.as_str();
        if target.is_empty() {
            return config.login().map_or_else(
                || {
                    LoginTarget::Hint(fill(
                        LOGIN_HINT_TEXT,
                        &[("target", CLI_TARGET_TEXT), ("instance", instance)],
                    ))
                },
                |login| LoginTarget::Cli(login.args.clone()),
            );
        }
        let Some(server) = config.mcp_servers.get(target) else {
            return LoginTarget::Unknown(fill(LOGIN_UNKNOWN_TEXT, &[("target", target)]));
        };
        server
            .login
            .as_ref()
            .filter(|login| !login.args.is_empty())
            .map_or_else(
                || {
                    LoginTarget::Hint(fill(
                        LOGIN_HINT_TEXT,
                        &[("target", target), ("instance", instance)],
                    ))
                },
                |login| LoginTarget::Mcp(target.to_owned(), login.args.clone()),
            )
    }

    fn alert_text(&self, alert: &AuthAlert) -> String {
        match alert {
            AuthAlert::Cli => AUTH_CLI_ALERT_TEXT.to_owned(),
            AuthAlert::Mcp(server) => match self.login_target(server) {
                LoginTarget::Mcp(..) => fill(AUTH_MCP_ALERT_TEXT, &[("server", server)]),
                LoginTarget::Hint(text) | LoginTarget::Unknown(text) => text,
                LoginTarget::Cli(_) => AUTH_CLI_ALERT_TEXT.to_owned(),
            },
        }
    }

    async fn forward_alerts(self: Arc<Self>, shutdown: CancellationToken) {
        let mut alerts = self.host.login.subscribe();
        loop {
            let alert = tokio::select! {
                () = shutdown.cancelled() => return,
                alert = alerts.recv() => alert,
            };
            match alert {
                Ok(alert) => self.say(self.options.owner, &self.alert_text(&alert)).await,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    }

    async fn login(&self, chat: i64, target: &str) {
        if self.login_flow().is_some() {
            return self.say(chat, LOGIN_BUSY_TEXT).await;
        }
        let (args, server) = match self.login_target(target) {
            LoginTarget::Cli(args) => (args, None),
            LoginTarget::Mcp(server, args) => (args, Some(server)),
            LoginTarget::Hint(text) | LoginTarget::Unknown(text) => {
                return self.say(chat, &text).await;
            }
        };
        let (flow, outputs) =
            match LoginFlow::spawn(&self.host.config, &args, crate::login::FLOW_TIMEOUT) {
                Ok(started) => started,
                Err(error) => {
                    return self
                        .say(chat, &format!("{LOGIN_START_FAILED_TEXT} {error}"))
                        .await;
                }
            };
        *self
            .flow
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(flow));
        self.say(chat, LOGIN_STARTED_TEXT).await;
        tokio::spawn(relay_login(
            Arc::clone(&self.client),
            Arc::clone(&self.host),
            Arc::clone(&self.flow),
            chat,
            server,
            outputs,
        ));
    }

    fn active(&self, chat: i64) -> Option<String> {
        self.host
            .store
            .setting(&active_key(chat))
            .ok()
            .flatten()
            .filter(|session| self.chat.session(session).is_ok())
    }

    fn activate(&self, chat: i64, session: &str) {
        let _ = self.host.store.set_setting(&active_key(chat), session);
    }

    fn active_or_new(&self, chat: i64) -> Result<String, ErrorKey> {
        if let Some(session) = self.active(chat) {
            return Ok(session);
        }
        let created = self
            .chat
            .create_session(&home_chat::model::CreateSession::default())?;
        self.activate(chat, &created.id);
        Ok(created.id)
    }

    async fn register_commands(&self) {
        for scope in CLEARED_SCOPES {
            if let Err(error) = self.client.delete_my_commands(scope).await {
                eprintln!("agent-host: telegram command menu cleanup ({scope}) failed: {error}");
            }
        }
        for scope in MENU_SCOPES {
            if let Err(error) = self
                .client
                .set_my_commands(scope, &self.options.commands)
                .await
            {
                eprintln!("agent-host: telegram command menu ({scope}) failed: {error}");
            }
        }
    }

    pub async fn run(self, shutdown: CancellationToken) {
        let bot = Arc::new(self);
        tokio::spawn(Arc::clone(&bot).forward_alerts(shutdown.clone()));
        bot.poll(shutdown).await;
    }

    async fn poll(self: Arc<Self>, shutdown: CancellationToken) {
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = self.register_commands() => {}
        }
        let mut offset: i64 = self
            .host
            .store
            .setting(OFFSET_KEY)
            .ok()
            .flatten()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        loop {
            let polled = tokio::select! {
                () = shutdown.cancelled() => return,
                polled = self.client.get_updates(offset, self.options.poll_timeout) => polled,
            };
            let updates = match polled {
                Ok(updates) => updates,
                Err(error) => {
                    eprintln!(
                        "{}",
                        json!({ "event": "telegram_poll_failed", "error": error.to_string() })
                    );
                    tokio::select! {
                        () = shutdown.cancelled() => return,
                        () = tokio::time::sleep(RETRY_DELAY) => continue,
                    }
                }
            };
            for update in updates {
                if let Some(id) = update["update_id"].as_i64() {
                    offset = offset.max(id + 1);
                }
                if self
                    .host
                    .threads
                    .get()
                    .is_some_and(|threads| threads.observe(&update))
                {
                    continue;
                }
                let card_chats = self
                    .watches
                    .as_ref()
                    .map(|watches| watches.card_chats())
                    .unwrap_or_default();
                self.handle(classify_with(&update, self.options.owner, &card_chats))
                    .await;
            }
            let _ = self.host.store.set_setting(OFFSET_KEY, &offset.to_string());
        }
    }

    async fn handle(self: &Arc<Self>, inbound: Inbound) {
        match inbound {
            Inbound::Ignore => {}
            Inbound::LeaveChat(chat) => {
                let _ = self.client.leave_chat(chat).await;
            }
            Inbound::Reply { chat, text } => {
                let _ = self.client.send_message(chat, text, None).await;
            }
            Inbound::Command { chat, command } => self.command(chat, &command).await,
            Inbound::Choice {
                chat,
                callback,
                session,
            } => self.choose(chat, &callback, &session).await,
            Inbound::Action {
                chat,
                callback,
                message,
                action,
            } if crate::tracks::worker::ACTIONS.contains(&action.as_str()) => {
                let bot = Arc::clone(self);
                tokio::spawn(async move { bot.act(chat, &callback, message, &action).await });
            }
            Inbound::Action {
                chat,
                callback,
                message,
                action,
            } => self.act(chat, &callback, message, &action).await,
            Inbound::Suggestion {
                chat,
                callback,
                message,
                text,
            } => self.suggest(chat, &callback, message, text).await,
            Inbound::Text {
                chat,
                message,
                text,
                quoted,
                reply_to,
            } => match self.login_flow() {
                Some(flow) if flow.answer(&text).await => self.say(chat, LOGIN_ANSWER_TEXT).await,
                _ => self.text(chat, message, text, quoted, reply_to).await,
            },
        }
    }

    async fn text(
        self: &Arc<Self>,
        chat: i64,
        message: i64,
        text: String,
        quoted: Option<QuotedMessage>,
        reply_to: Option<i64>,
    ) {
        if let Some((card, action)) = reply_to.and_then(|prompt| {
            self.tracks
                .as_ref()
                .and_then(|tracks| tracks.take_worker_prompt(prompt))
        }) {
            let bot = Arc::clone(self);
            tokio::spawn(async move { bot.worker_comment(chat, card, &action, &text).await });
            return;
        }
        if let Some(card) = reply_to
            && self.replace_draft(card, &text).await
        {
            return;
        }
        let card_turn = reply_to.and_then(|card| {
            self.tracks
                .as_ref()
                .and_then(|tracks| tracks.reply_turn(card, &text))
                .or_else(|| {
                    self.watches
                        .as_ref()
                        .and_then(|watches| watches.reply_turn(card, &text))
                })
        });
        if let Some(turn) = card_turn {
            self.send_card_turn(chat, message, &turn, &format!("tg-{chat}-{message}"))
                .await;
            return;
        }
        if crate::local_commands::find(&self.host.config, &text).is_some() {
            let bot = Arc::clone(self);
            tokio::spawn(async move {
                if let Some(reply) = crate::local_commands::run(&bot.host.config, &text).await {
                    bot.say_local(chat, &reply).await;
                }
            });
            return;
        }
        let session = reply_to.and_then(|message| self.session_of(message));
        self.start_turn(chat, message, text, quoted, session).await;
    }

    fn session_of(&self, message: i64) -> Option<String> {
        self.host
            .store
            .message_session(message)
            .ok()
            .flatten()
            .filter(|session| self.chat.session(session).is_ok())
    }

    async fn command(&self, chat: i64, command: &Command) {
        match command {
            Command::Help => self.say(chat, &help_text(&self.options.commands)).await,
            Command::New => self.start_new(chat).await,
            Command::Chats => self.list(chat).await,
            Command::Cancel => self.cancel(chat).await,
            Command::Login(target) => self.login(chat, target).await,
            Command::Watch(args) => self.watch(chat, args).await,
            Command::Run(id) => self.run_watch(chat, id).await,
            Command::Sync => self.sync(chat).await,
        }
    }

    async fn suggest(&self, chat: i64, callback: &str, message: i64, text: String) {
        let _ = self.client.answer_callback(callback, &text).await;
        let _ = self
            .client
            .edit_keyboard(chat, message, &Value::Array(Vec::new()))
            .await;
        if let Some(command) = text.strip_prefix('/').and_then(command_of) {
            self.command(chat, &command).await;
        } else {
            let session = self.session_of(message);
            self.start_turn(chat, message, text, None, session).await;
        }
    }

    async fn sync(&self, chat: i64) {
        match &self.tracks {
            Some(tracks) if tracks.start_sync() => {}
            Some(_) => self.say(chat, crate::tracks::text::SYNC_BUSY_TEXT).await,
            None => self.say(chat, crate::tracks::text::NONE_TEXT).await,
        }
    }

    async fn worker_comment(&self, chat: i64, card: i64, action: &str, text: &str) {
        let pressing = self
            .card_actions()
            .press(crate::cards::Target::Telegram(card), action, Some(text))
            .await;
        let notice = match pressing {
            Ok(Pressing {
                pressed:
                    Some(
                        Pressed::Swap {
                            note: Some(notice), ..
                        }
                        | Pressed::Notice(notice),
                    ),
                ..
            }) => notice,
            Ok(pressing) => pressing
                .note()
                .unwrap_or_else(|| crate::watch::text::ACTION_GONE_TEXT.to_owned()),
            Err(_) => crate::watch::text::ACTION_GONE_TEXT.to_owned(),
        };
        let _ = self.client.send_message(chat, &notice, Some(card)).await;
    }

    async fn replace_draft(&self, message: i64, text: &str) -> bool {
        if let Some(tracks) = &self.tracks
            && tracks.replace_draft(message, text).await
        {
            return true;
        }
        match &self.watches {
            Some(watches) => watches.replace_draft(message, text).await,
            None => false,
        }
    }

    fn card_actions(&self) -> crate::cards::Actions {
        crate::cards::Actions::new(Arc::clone(&self.host), Arc::clone(&self.chat))
            .with_sources(self.watches.clone(), self.tracks.clone())
    }

    async fn act(&self, from: i64, callback: &str, pressed: i64, action: &str) {
        let owner = self.options.owner;
        let (key, chat, message) = if from == owner {
            Some((pressed, owner, pressed))
        } else {
            crate::cards::remote_key(&self.host, from, pressed).map(|key| (key, owner, 0))
        }
        .unwrap_or((0, owner, 0));
        let actions = self.card_actions();
        let pressing = if key == 0 {
            Err(ErrorKey::ChatCardNotFound)
        } else {
            actions
                .press(crate::cards::Target::Telegram(key), action, None)
                .await
        };
        let Ok(pressing) = pressing else {
            let _ = self
                .client
                .answer_callback(callback, crate::watch::text::ACTION_GONE_TEXT)
                .await;
            return;
        };
        let turn = match pressing.pressed {
            Some(Pressed::Turn(turn)) => turn,
            Some(Pressed::Notice(notice)) if action == crate::watch::PROMOTE_ACTION => {
                let _ = self.client.answer_callback(callback, &notice).await;
                return;
            }
            Some(Pressed::Notice(notice)) => {
                let _ = self.client.answer_callback(callback, &notice).await;
                let _ = self
                    .client
                    .send_message(chat, &notice, Some(message).filter(|id| *id > 0))
                    .await;
                return;
            }
            Some(Pressed::Edit) => {
                let (label, ask) = match action {
                    crate::tracks::WORKER_COMMENT_ACTION => (
                        crate::tracks::text::WORKER_COMMENT_LABEL,
                        crate::tracks::text::WORKER_COMMENT_PROMPT_TEXT,
                    ),
                    crate::tracks::WORKER_ANSWER_ACTION => (
                        crate::tracks::text::WORKER_ANSWER_LABEL,
                        crate::tracks::text::WORKER_ANSWER_PROMPT_TEXT,
                    ),
                    _ => (
                        crate::watch::text::EDIT_LABEL,
                        crate::watch::text::EDIT_PROMPT_TEXT,
                    ),
                };
                let _ = self.client.answer_callback(callback, label).await;
                if let Ok(prompt) = self
                    .client
                    .send_message(chat, ask, Some(message).filter(|id| *id > 0))
                    .await
                {
                    actions.begin_edit(key, prompt, action);
                }
                return;
            }
            Some(Pressed::Swap { note, .. }) => {
                let _ = self
                    .client
                    .answer_callback(callback, note.as_deref().unwrap_or_default())
                    .await;
                if let Some(note) = note {
                    let _ = self
                        .client
                        .send_message(chat, &note, Some(message).filter(|id| *id > 0))
                        .await;
                }
                return;
            }
            None => {
                let note = pressing
                    .note()
                    .unwrap_or_else(|| crate::watch::text::ACTION_GONE_TEXT.to_owned());
                let _ = self.client.answer_callback(callback, &note).await;
                return;
            }
        };
        let started = fill(
            crate::watch::text::ACTION_STARTED_TEXT,
            &[("label", &turn.label)],
        );
        let _ = self.client.answer_callback(callback, &started).await;
        let reply = self
            .send_card_turn(chat, message, &turn, &format!("tg-action-{callback}"))
            .await;
        if let Some(reply) = reply.filter(|_| action == crate::watch::SEND_ACTION) {
            actions.follow_send(pressing.key, reply);
        }
    }

    async fn run_watch(&self, chat: i64, id: &str) {
        let Some(watches) = self.watches.clone() else {
            return self.say(chat, crate::watch::text::NONE_TEXT).await;
        };
        let client = Arc::clone(&self.client);
        let store = Arc::clone(&self.host.store);
        let session = watches.delivery_session(id);
        let keyboard = suggestion_keyboard(&crate::watch::summary_suggestions(id));
        let reply = watches.run_command(Some(id).filter(|id| !id.is_empty()), move |summary| {
            Box::pin(async move {
                if let Ok(message) = client.send_choices(chat, &summary, &keyboard).await {
                    link_message(&store, message, &session);
                }
            })
        });
        self.say(chat, &reply).await;
    }

    async fn watch(&self, chat: i64, args: &str) {
        use crate::watch::text as watch_text;
        let Some(watches) = self.watches.clone() else {
            return self.say(chat, watch_text::NONE_TEXT).await;
        };
        let words: Vec<&str> = args.split_whitespace().collect();
        match words.as_slice() {
            [] => self.say(chat, &watch_list(&watches)).await,
            [id, "run"] => self.run_watch(chat, id).await,
            _ => self.say(chat, watch_text::USAGE_TEXT).await,
        }
    }

    async fn say(&self, chat: i64, text: &str) {
        let _ = self.client.send_message(chat, text, None).await;
    }

    async fn say_local(&self, chat: i64, reply: &crate::local_commands::LocalReply) {
        match reply {
            crate::local_commands::LocalReply::Markdown(text) => self.say_rich(chat, text).await,
            crate::local_commands::LocalReply::Html(html) => {
                let part = crate::markup::Part {
                    html: html.clone(),
                    plain: reply.plain(),
                };
                let none = Value::Array(Vec::new());
                if let Err(error) = self.client.send_rich(chat, &part, &none, None).await {
                    eprintln!(
                        "{}",
                        json!({ "event": "local_command_reply_failed", "error": error.to_string() })
                    );
                }
            }
        }
    }

    async fn say_rich(&self, chat: i64, text: &str) {
        let none = Value::Array(Vec::new());
        for part in crate::markup::split_for_telegram(text, text::MESSAGE_LIMIT) {
            if let Err(error) = self.client.send_rich(chat, &part, &none, None).await {
                eprintln!(
                    "{}",
                    json!({ "event": "local_command_reply_failed", "error": error.to_string() })
                );
                return;
            }
        }
    }

    async fn start_new(&self, chat: i64) {
        match self
            .chat
            .create_session(&home_chat::model::CreateSession::default())
        {
            Ok(created) => {
                self.activate(chat, &created.id);
                self.say(chat, NEW_TEXT).await;
            }
            Err(key) => self.say(chat, key_failure(key).text()).await,
        }
    }

    async fn list(&self, chat: i64) {
        let sessions = self
            .chat
            .sessions(false)
            .map(|list| list.sessions)
            .unwrap_or_default();
        if sessions.is_empty() {
            return self.say(chat, NO_CHATS_TEXT).await;
        }
        let active = self.active(chat);
        let keyboard = choices(&sessions, active.as_deref());
        let _ = self.client.send_choices(chat, CHATS_TEXT, &keyboard).await;
    }

    async fn choose(&self, chat: i64, callback: &str, session: &str) {
        let Ok(chosen) = self.chat.session(session) else {
            let _ = self
                .client
                .answer_callback(callback, MISSING_CHAT_TEXT)
                .await;
            return;
        };
        self.activate(chat, &chosen.id);
        let title = chosen.title.as_deref().unwrap_or(UNTITLED_TEXT);
        let _ = self.client.answer_callback(callback, title).await;
        self.say(chat, &format!("{SWITCHED_TEXT} {title}")).await;
    }

    async fn cancel(&self, chat: i64) {
        let current = self
            .active(chat)
            .and_then(|session| self.chat.running_in(&session).into_iter().next());
        let stopped = current.is_some_and(|id| self.chat.stop(&id).is_ok());
        let reply = if stopped { CANCELLED_TEXT } else { IDLE_TEXT };
        self.say(chat, reply).await;
    }

    async fn start_turn(
        &self,
        chat: i64,
        message: i64,
        text: String,
        quoted: Option<QuotedMessage>,
        target: Option<String>,
    ) {
        if self.host.login.status() == crate::login::LoginStatus::Required {
            let _ = self
                .client
                .send_message(chat, LOGIN_TEXT, Some(message))
                .await;
            return;
        }
        let session = match self.active_or_new(chat) {
            Ok(session) => session,
            Err(key) => return self.say(chat, key_failure(key).text()).await,
        };
        if let Some((name, args)) = split_command(&text).filter(|(name, _)| {
            self.options
                .runner_commands
                .iter()
                .any(|known| known == name)
        }) {
            let host = Arc::clone(&self.host);
            let client = Arc::clone(&self.client);
            let channel = self.options.channel.clone();
            let (name, args) = (name.to_owned(), args.to_owned());
            tokio::spawn(async move {
                let _ = client.send_typing(chat).await;
                let reply = match host.command(&session, &channel, &name, &args).await {
                    Ok(text) => text,
                    Err(crate::host::HostError::Busy(_)) => COMMAND_BUSY_TEXT.to_owned(),
                    Err(error) => format!("{COMMAND_FAILED_TEXT} {error}"),
                };
                for part in text::split(&reply, text::MESSAGE_LIMIT) {
                    let _ = client.send_message(chat, &part, Some(message)).await;
                }
            });
            return;
        }
        let session = target.unwrap_or(session);
        let text = with_quote(text, quoted.filter(|_| self.options.quote_context));
        let request = SendRequest {
            client_id: format!("tg-{chat}-{message}"),
            session_id: Some(session),
            text,
            reply_to: None,
            attachments: Vec::new(),
        };
        self.send_into(chat, message, || self.chat.send(&request))
            .await;
    }

    async fn send_card_turn(
        &self,
        chat: i64,
        message: i64,
        turn: &crate::watch::WatchTurn,
        client_id: &str,
    ) -> Option<String> {
        self.send_into(chat, message, || {
            crate::cards::send_turn(&self.host, &self.chat, turn, client_id)
        })
        .await
    }

    async fn send_into(
        &self,
        chat: i64,
        message: i64,
        send: impl FnOnce() -> Result<SendResponse, ErrorKey> + Send,
    ) -> Option<String> {
        let events = self.chat.subscribe();
        let reply = match send() {
            Ok(sent) => sent.reply,
            Err(key) => {
                self.say(chat, key_failure(key).text()).await;
                return None;
            }
        };
        let (updates, received) = mpsc::unbounded_channel();
        let follower = Arc::clone(&self.chat);
        let followed = reply.id.clone();
        let host = Arc::clone(&self.host);
        tokio::spawn(async move {
            let deltas = updates.clone();
            let reply = follower
                .follow(events, &followed, |delta| {
                    let _sent = deltas.send(Update::Delta(delta.to_owned()));
                })
                .await;
            let _sent = updates.send(Update::Final(Box::new(settled(&host, reply))));
        });
        let shown = Reply {
            client: Arc::clone(&self.client),
            store: Arc::clone(&self.host.store),
            session: reply.session_id,
            chat,
            reply_to: message,
            sent: Vec::new(),
        };
        tokio::spawn(stream_reply(shown, received, self.options.edit_interval));
        Some(reply.id)
    }
}

#[must_use]
pub fn watch_list(watches: &crate::watch::Watches) -> String {
    use crate::watch::text as watch_text;
    let statuses = watches.statuses();
    if statuses.is_empty() {
        return watch_text::NONE_TEXT.to_owned();
    }
    let lines: Vec<String> = statuses
        .iter()
        .map(|status| {
            let error = status
                .last_error
                .as_deref()
                .map_or_else(String::new, |error| {
                    fill(watch_text::LIST_ERROR, &[("error", error)])
                });
            fill(
                watch_text::LIST_LINE,
                &[
                    ("id", &status.id),
                    ("title", &status.title),
                    (
                        "last_run",
                        status.last_run.as_deref().unwrap_or(watch_text::NEVER_TEXT),
                    ),
                    ("pending", &status.pending.to_string()),
                    ("error", &error),
                ],
            )
        })
        .collect();
    format!(
        "{}
{}",
        watch_text::LIST_HEADER,
        lines.join(
            "
"
        )
    )
}

async fn relay_login(
    client: Arc<TelegramClient>,
    host: Arc<Host>,
    slot: Arc<std::sync::Mutex<Option<Arc<LoginFlow>>>>,
    chat: i64,
    server: Option<String>,
    mut outputs: mpsc::UnboundedReceiver<FlowOutput>,
) {
    let mut pending = String::new();
    let success = loop {
        let next = if pending.is_empty() {
            outputs.recv().await
        } else {
            let Ok(next) = tokio::time::timeout(LOGIN_OUTPUT_SETTLE, outputs.recv()).await else {
                send_parts(&client, chat, &std::mem::take(&mut pending)).await;
                continue;
            };
            next
        };
        match next {
            Some(FlowOutput::Text(text)) => pending.push_str(&text),
            Some(FlowOutput::Finished(success)) => break success,
            None => break false,
        }
    };
    send_parts(&client, chat, &pending).await;
    *slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    let signed_in = match &server {
        None => success && host.login.status() == crate::login::LoginStatus::Ok,
        Some(_) => success,
    };
    let reply = if signed_in {
        LOGIN_DONE_TEXT.to_owned()
    } else {
        fill(LOGIN_FAILED_TEXT, &[("instance", &host.config.instance)])
    };
    let _ = client.send_message(chat, &reply, None).await;
}

async fn send_parts(client: &TelegramClient, chat: i64, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    for part in text::split(text, text::MESSAGE_LIMIT) {
        let _ = client.send_message(chat, &part, None).await;
    }
}

enum Update {
    Delta(String),
    Final(Box<Result<Message, FailureKind>>),
}

fn final_text(reply: Result<Message, FailureKind>, buffer: &str) -> String {
    let failure = match reply {
        Ok(message) if message.text.trim().is_empty() => {
            return EMPTY_TEXT.to_owned();
        }
        Ok(message) => return message.text,
        Err(kind) => kind.text(),
    };
    if buffer.trim().is_empty() {
        return failure.to_owned();
    }
    format!("{buffer}\n\n{failure}")
}

fn link_message(store: &Store, message: i64, session: &str) {
    if let Err(error) = store.link_message(message, session) {
        eprintln!(
            "{}",
            json!({ "event": "bot_message_not_linked", "message": message, "error": error.to_string() })
        );
    }
}

struct Reply {
    client: Arc<TelegramClient>,
    store: Arc<Store>,
    session: String,
    chat: i64,
    reply_to: i64,
    sent: Vec<(i64, String)>,
}

impl Reply {
    async fn send(&self, part: &str) -> Option<i64> {
        let reply_to = self
            .sent
            .is_empty()
            .then_some(self.reply_to)
            .filter(|id| *id > 0);
        let sent = self.client.send_message(self.chat, part, reply_to).await;
        let id = sent
            .inspect_err(|error| {
                eprintln!(
                    "{}",
                    json!({ "event": "telegram_reply_not_sent", "error": error.to_string() })
                );
            })
            .ok()?;
        link_message(&self.store, id, &self.session);
        Some(id)
    }

    async fn render(&mut self, text: &str) -> bool {
        let mut complete = true;
        for (index, part) in text::split(text, text::MESSAGE_LIMIT)
            .into_iter()
            .enumerate()
        {
            let part = if part.is_empty() {
                text::PLACEHOLDER.to_owned()
            } else {
                part
            };
            let Some((id, shown)) = self.sent.get_mut(index) else {
                match self.send(&part).await {
                    Some(id) => self.sent.push((id, part)),
                    None => return false,
                }
                continue;
            };
            if *shown == part {
                continue;
            }
            if self
                .client
                .edit_message(self.chat, *id, &part)
                .await
                .is_ok()
            {
                *shown = part;
            } else {
                complete = false;
            }
        }
        complete
    }

    async fn finish(&mut self, text: &str) {
        if self.render(text).await {
            return;
        }
        tokio::time::sleep(FINAL_RETRY_DELAY).await;
        if self.render(text).await {
            return;
        }
        self.sent.clear();
        self.render(text).await;
    }
}

async fn stream_reply(
    mut reply: Reply,
    mut updates: mpsc::UnboundedReceiver<Update>,
    interval: Duration,
) {
    let client = Arc::clone(&reply.client);
    let chat = reply.chat;
    let _ = client.send_typing(chat).await;
    reply.render(text::PLACEHOLDER).await;
    let mut buffer = String::new();
    let mut last_edit = Instant::now();
    let mut typing = tokio::time::interval_at(Instant::now() + TYPING_INTERVAL, TYPING_INTERVAL);
    typing.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let shown = loop {
        let update = tokio::select! {
            update = updates.recv() => update,
            _ = typing.tick() => {
                let _ = client.send_typing(chat).await;
                if !buffer.is_empty() {
                    reply.render(&buffer).await;
                    last_edit = Instant::now();
                }
                continue;
            }
        };
        match update {
            Some(Update::Delta(delta)) => {
                buffer.push_str(&delta);
                if last_edit.elapsed() >= interval {
                    reply.render(&buffer).await;
                    last_edit = Instant::now();
                }
            }
            Some(Update::Final(outcome)) => {
                let keyboard = outcome
                    .as_ref()
                    .as_ref()
                    .map(|message| suggestion_keyboard(&message.suggestions))
                    .unwrap_or_default();
                break (final_text(*outcome, &buffer), keyboard);
            }
            None => {
                break (
                    final_text(Err(FailureKind::Agent), &buffer),
                    Value::Array(Vec::new()),
                );
            }
        }
    };
    let (shown, keyboard) = shown;
    reply.finish(&shown).await;
    if let Some((last, _)) = reply
        .sent
        .last()
        .filter(|_| keyboard.as_array().is_some_and(|rows| !rows.is_empty()))
    {
        let _ = client.edit_keyboard(chat, *last, &keyboard).await;
    }
}

#[must_use]
pub fn suggestion_keyboard(suggestions: &[home_chat::suggestions::Suggestion]) -> Value {
    let row: Vec<Value> = suggestions
        .iter()
        .map(|suggestion| {
            (
                suggestion,
                format!("{SUGGESTION_PREFIX}{}", suggestion.text),
            )
        })
        .filter(|(_, data)| data.len() <= CALLBACK_DATA_BYTES)
        .map(|(suggestion, data)| json!({ "text": suggestion.label, "callback_data": data }))
        .collect();
    match row.is_empty() {
        true => Value::Array(Vec::new()),
        false => json!([row]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn private(from: Value, extra: Value) -> Value {
        let mut message = json!({ "message_id": 3, "chat": { "id": 1, "type": "private" } });
        message["from"] = from;
        if let (Value::Object(target), Value::Object(fields)) = (&mut message, extra) {
            target.extend(fields);
        }
        json!({ "update_id": 1, "message": message })
    }

    #[test]
    fn only_the_owner_in_a_private_chat_is_served() {
        assert_eq!(
            classify(&private(json!({ "id": 2 }), json!({ "text": "x" })), 1),
            Inbound::Ignore
        );
        assert_eq!(
            classify(
                &private(json!({ "id": 1, "is_bot": true }), json!({ "text": "x" })),
                1
            ),
            Inbound::Ignore
        );
        assert_eq!(
            classify(&json!({ "update_id": 1, "edited_message": {} }), 1),
            Inbound::Ignore
        );
        let group = json!({ "update_id": 1, "message": { "chat": { "id": -5, "type": "supergroup" }, "from": { "id": 1 } } });
        assert_eq!(classify(&group, 1), Inbound::LeaveChat(-5));
    }

    #[test]
    fn commands_text_and_media() {
        let command = classify(
            &private(
                json!({ "id": 1 }),
                json!({ "text": "/cancel@agent_bot now" }),
            ),
            1,
        );
        assert_eq!(
            command,
            Inbound::Command {
                chat: 1,
                command: Command::Cancel
            }
        );
        let unknown = classify(
            &private(json!({ "id": 1 }), json!({ "text": "/weather" })),
            1,
        );
        assert!(matches!(unknown, Inbound::Text { ref text, .. } if text == "/weather"));
        let photo = classify(&private(json!({ "id": 1 }), json!({ "photo": [] })), 1);
        assert_eq!(
            photo,
            Inbound::Reply {
                chat: 1,
                text: UNSUPPORTED_TEXT
            }
        );
        let audio = classify(&private(json!({ "id": 1 }), json!({ "audio": {} })), 1);
        assert_eq!(
            audio,
            Inbound::Reply {
                chat: 1,
                text: VOICE_TEXT
            }
        );
    }
}
