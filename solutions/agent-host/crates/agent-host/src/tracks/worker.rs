use std::sync::Arc;
use std::sync::PoisonError;
use std::time::Duration;

use agent_work::{AgentWork, SendWork, StartWork, WorkError, WorkResult, WorkState};
use bb_targets::MAX_PROMPT_BYTES;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::store::{Track, TrackStatus, Upsert, Worker, WorkerState};
use super::{Tracks, shown_title, text};
use crate::agents::Agents;
use crate::bb_tools::Target;
use crate::config::Backend;
use crate::telegram::fill;
use crate::watch::Pressed;

pub const WORKER_ACTION: &str = "track-worker";
pub const WORKER_START_ACTION: &str = "track-worker-start";
pub const WORKER_COMMENT_ACTION: &str = "track-worker-comment";
pub const WORKER_CANCEL_ACTION: &str = "track-worker-cancel";
pub const WORKER_ANSWER_ACTION: &str = "track-worker-answer";
pub const WORKER_STOP_ACTION: &str = "track-worker-stop";
pub const ACTIONS: [&str; 6] = [
    WORKER_ACTION,
    WORKER_START_ACTION,
    WORKER_COMMENT_ACTION,
    WORKER_CANCEL_ACTION,
    WORKER_ANSWER_ACTION,
    WORKER_STOP_ACTION,
];
pub const TEXT_ACTIONS: [&str; 2] = [WORKER_COMMENT_ACTION, WORKER_ANSWER_ACTION];
const NOTES_SHOWN: usize = 10;
const NOTE_CHARS: usize = 300;
const PROMPT_CHARS: usize = 7000;
const SETTLE_TRIES: u32 = 30;
const LINE_CHARS: usize = 300;
const MARKER_PREFIX: &str = "TRACK-";
const VOICE_MARK: char = '\u{1F50A}';

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    Ask(String),
    Review(String),
    Done(String),
    Failed(String),
}

pub struct Unsettled {
    worker: Worker,
    tries: u32,
}

impl Unsettled {
    #[must_use]
    pub const fn new(worker: Worker) -> Self {
        Self { worker, tries: 0 }
    }
}

enum Launch {
    Started(String),
    Refused(String),
    Unsure,
}

enum Settled {
    Started(String),
    Not(String),
    Later,
}

fn one_line(text: &str) -> String {
    home_chat::store::truncate(
        &text.split_whitespace().collect::<Vec<_>>().join(" "),
        LINE_CHARS,
    )
}

#[must_use]
pub fn parse_report(answer: &str) -> Option<Report> {
    let lines: Vec<&str> = answer
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with(VOICE_MARK))
        .collect();
    let marked = lines.iter().rev().find_map(|line| {
        let rest = line
            .trim_matches('*')
            .trim_matches('`')
            .strip_prefix(MARKER_PREFIX)?;
        let (kind, value) = rest.split_once(':')?;
        let value = one_line(value);
        match kind.trim() {
            "ASK" => Some(Report::Ask(value)),
            "REVIEW" => Some(Report::Review(value)),
            "DONE" => Some(Report::Done(value)),
            "FAILED" => Some(Report::Failed(value)),
            _ => None,
        }
    });
    marked.or_else(|| lines.last().map(|line| Report::Ask(one_line(line))))
}

const fn place(backend: Backend) -> &'static str {
    match backend {
        Backend::Bb => text::BB_PLACE,
        Backend::Hub => text::HUB_PLACE,
    }
}

fn is_marked(answer: &str) -> bool {
    answer.contains(MARKER_PREFIX)
}

fn button(id: &str, label: &str) -> (String, String) {
    (id.to_owned(), label.to_owned())
}

#[must_use]
pub fn worker_button() -> (String, String) {
    button(WORKER_ACTION, text::WORKER_LABEL)
}

#[must_use]
pub fn worker_choices() -> Vec<(String, String)> {
    vec![
        button(WORKER_START_ACTION, text::WORKER_START_LABEL),
        button(WORKER_COMMENT_ACTION, text::WORKER_COMMENT_LABEL),
        button(WORKER_CANCEL_ACTION, text::WORKER_CANCEL_LABEL),
    ]
}

#[must_use]
pub fn running_buttons(state: WorkerState) -> Vec<(String, String)> {
    let mut buttons = Vec::new();
    if state == WorkerState::Asking {
        buttons.push(button(WORKER_ANSWER_ACTION, text::WORKER_ANSWER_LABEL));
    }
    buttons.push(button(WORKER_STOP_ACTION, text::WORKER_STOP_LABEL));
    buttons
}

#[must_use]
pub fn child_command(target: &Target, child_reasoning: &str) -> Option<String> {
    if target.project_id.is_empty()
        || target.choice.provider.is_empty()
        || target.choice.model.is_empty()
    {
        return None;
    }
    let mut parts = vec![
        "bb thread spawn --parent-self --lifecycle-owner-thread \"$BB_THREAD_ID\"".to_owned(),
        format!("--project {}", target.project_id),
    ];
    if let Some(machine) = &target.machine {
        parts.push(format!("--machine {machine}"));
    }
    parts.push(format!("--provider {}", target.choice.provider));
    parts.push(format!("--model {}", target.choice.model));
    parts.push(format!("--reasoning-level {child_reasoning}"));
    parts.push("--title \"<parent ref> · <subtask in a few words>\" --prompt-file -".to_owned());
    Some(parts.join(" "))
}

#[must_use]
pub fn worker_prompt(
    track: &Track,
    comment: Option<&str>,
    backend: Backend,
    children: Option<&str>,
    extra: Option<&str>,
) -> String {
    let line = |template: &str, value: &str| fill(template, &[("value", value)]);
    let report = |edge: &str| fill(text::WORKER_REPORT_RULES, &[("edge", edge)]);
    let (report, helpers) = match (backend, children) {
        (Backend::Hub, _) => (
            format!("{}\n{}", report("start"), text::WORKER_SHORT_REPORT_RULES),
            text::WORKER_ALONE_RULES.to_owned(),
        ),
        (Backend::Bb, Some(command)) => (
            report("end"),
            fill(text::WORKER_CHILD_RULES, &[("command", command)]),
        ),
        (Backend::Bb, None) => (report("end"), text::WORKER_NO_CHILD_RULES.to_owned()),
    };
    let mut lines = vec![
        text::WORKER_PROMPT.to_owned(),
        String::new(),
        report,
        String::new(),
        helpers,
        String::new(),
        text::WORKER_TRACK_HEADER.to_owned(),
        line(text::WORKER_TITLE_LINE, shown_title(track)),
        line(text::WORKER_STATUS_LINE, track.status.as_str()),
    ];
    if !track.next_step.trim().is_empty() {
        lines.push(line(text::WORKER_NEXT_LINE, track.next_step.trim()));
    }
    if let Some(target) = track.reply_target() {
        lines.push(line(text::WORKER_REPLY_LINE, target));
    }
    let links: Vec<String> = track
        .links
        .iter()
        .filter(|link| !link.url.trim().is_empty())
        .map(|link| match link.label.trim() {
            "" => format!("- {}", link.url.trim()),
            label => format!("- {label}: {}", link.url.trim()),
        })
        .collect();
    if !links.is_empty() {
        lines.push(text::WORKER_LINKS_HEADER.to_owned());
        lines.extend(links);
    }
    let notes: Vec<String> = track
        .history
        .iter()
        .rev()
        .take(NOTES_SHOWN)
        .rev()
        .map(|note| {
            format!(
                "- {}",
                home_chat::store::truncate(note.text.trim(), NOTE_CHARS)
            )
        })
        .collect();
    if !notes.is_empty() {
        lines.push(text::WORKER_NOTES_HEADER.to_owned());
        lines.extend(notes);
    }
    if let Some(comment) = comment.map(str::trim).filter(|comment| !comment.is_empty()) {
        lines.push(String::new());
        lines.push(text::WORKER_COMMENT_HEADER.to_owned());
        lines.push(comment.to_owned());
    }
    if let Some(extra) = extra.map(str::trim).filter(|extra| !extra.is_empty()) {
        lines.push(String::new());
        lines.push(extra.to_owned());
    }
    lines.join("\n")
}

fn result_text(result: &WorkResult) -> &str {
    result.detail["tail"].as_str().unwrap_or(&result.text)
}

fn worker_key(press: &str) -> String {
    format!("track-worker-{press}")
}

fn is_gone(error: &WorkError) -> bool {
    matches!(error.code.as_str(), "thread_not_found" | "task_unknown")
        || error.message.contains("not found")
}

fn is_access_closed(error: &WorkError) -> bool {
    matches!(error.code.as_str(), "no_grant" | "not_enrolled")
}

fn may_have_started(error: &WorkError) -> bool {
    error.code == "unavailable"
}

fn may_pass(error: &WorkError) -> bool {
    matches!(
        error.code.as_str(),
        "unavailable" | "relay_away" | "node_away" | "node_locked" | "busy"
    )
}

struct TrackChange {
    status: TrackStatus,
    next_step: String,
    note: String,
}

impl Tracks {
    fn agents(&self) -> Option<&Arc<Agents>> {
        self.host.agents.get()
    }

    fn thread_link(&self, thread: &str, backend: Backend) -> String {
        let template = self
            .host
            .config
            .bb
            .as_ref()
            .and_then(|bb| bb.thread_url.as_deref());
        match (backend, template) {
            (Backend::Hub, _) => fill(text::HUB_THREAD, &[("id", thread)]),
            (Backend::Bb, None) => thread.to_owned(),
            (Backend::Bb, Some(template)) => {
                crate::markup::link(thread, &template.replace("{id}", thread))
            }
        }
    }

    #[must_use]
    pub fn worker_actions(&self, track: &Track) -> Vec<(String, String)> {
        if self.host.config.bb.is_none() {
            return Vec::new();
        }
        let closed = track.status == TrackStatus::Done;
        match self.store.active_worker(&track.id) {
            Some(worker) if closed && worker.state != WorkerState::Starting => {
                vec![button(WORKER_STOP_ACTION, text::WORKER_STOP_LABEL)]
            }
            None if closed => Vec::new(),
            Some(worker) if worker.state != WorkerState::Starting => running_buttons(worker.state),
            Some(_) => Vec::new(),
            None => vec![worker_button()],
        }
    }

    #[must_use]
    pub fn worker_line(&self, track: &Track) -> Option<String> {
        let worker = self.store.active_worker(&track.id)?;
        let template = match worker.state {
            WorkerState::Asking => text::WORKER_ASKING_LINE,
            WorkerState::Blocked => text::WORKER_BLOCKED_LINE,
            WorkerState::Running => text::WORKER_RUNNING_LINE,
            _ => return None,
        };
        Some(fill(
            template,
            &[
                ("thread", &self.thread_link(&worker.thread, worker.backend)),
                ("place", place(worker.backend)),
            ],
        ))
    }

    fn swap(&self, track: &Track, note: Option<String>) -> Pressed {
        Pressed::Swap {
            actions: self.worker_actions(track),
            note,
        }
    }

    pub(crate) fn press_worker(&self, track: &Track, action: &str) -> Pressed {
        match action {
            WORKER_ACTION => match self.store.offer_worker(&track.id) {
                _ if self.host.config.bb.is_none() => {
                    Pressed::Notice(text::WORKER_UNAVAILABLE_TEXT.to_owned())
                }
                Ok(Some(_)) => Pressed::Swap {
                    actions: worker_choices(),
                    note: None,
                },
                Ok(None) => self.swap(track, Some(text::WORKER_BUSY_TEXT.to_owned())),
                Err(error) => Pressed::Notice(fill(
                    text::WORKER_FAILED_TEXT,
                    &[("reason", &error.to_string())],
                )),
            },
            WORKER_CANCEL_ACTION => {
                let _dropped = self.store.drop_worker(&track.id);
                self.swap(track, None)
            }
            _ => Pressed::Edit,
        }
    }

    pub fn begin_worker_prompt(&self, card: i64, prompt: i64, action: &str) -> bool {
        self.owns(card) && self.store.begin_worker_prompt(card, prompt, action).is_ok()
    }

    #[must_use]
    pub fn take_worker_prompt(&self, message: i64) -> Option<(i64, String)> {
        self.store.take_worker_prompt(message).ok().flatten()
    }

    pub async fn worker_press(
        &self,
        card: i64,
        action: &str,
        text_given: Option<&str>,
    ) -> Option<Pressed> {
        let track = self.card_track(card)?;
        match (action, text_given) {
            (WORKER_START_ACTION, _) => Some(self.start_worker(&track, None).await),
            (WORKER_COMMENT_ACTION, Some(comment)) => {
                Some(self.start_worker(&track, Some(comment)).await)
            }
            (WORKER_ANSWER_ACTION, Some(answer)) => Some(self.answer_worker(&track, answer).await),
            (WORKER_STOP_ACTION, _) => Some(self.stop_worker(&track).await),
            _ => None,
        }
    }

    fn is_closed(&self, track_id: &str) -> bool {
        self.store
            .get(track_id)
            .is_ok_and(|track| track.status == TrackStatus::Done)
    }

    fn change_track(&self, track_id: &str, change: TrackChange) -> Option<Track> {
        if self.is_closed(track_id) {
            self.note_track(track_id, change.note);
            return self.store.get(track_id).ok();
        }
        let request = Upsert {
            id: Some(track_id.to_owned()),
            status: Some(change.status),
            next_step: Some(change.next_step),
            note: Some(change.note),
            ..Upsert::default()
        };
        match self.store.upsert(request, self.now()) {
            Ok(upserted) => Some(upserted.track),
            Err(error) => {
                eprintln!(
                    "{}",
                    json!({ "event": "track_worker_update_failed", "track": track_id, "error": error.to_string() })
                );
                None
            }
        }
    }

    fn note_track(&self, track_id: &str, note: String) {
        let request = Upsert {
            id: Some(track_id.to_owned()),
            note: Some(note),
            ..Upsert::default()
        };
        let _noted = self.store.upsert(request, self.now());
    }

    async fn start_worker(&self, track: &Track, comment: Option<&str>) -> Pressed {
        let Some(press) = self.store.claim_worker(&track.id).ok().flatten() else {
            return self.swap(track, Some(text::WORKER_BUSY_TEXT.to_owned()));
        };
        let launch = self.spawn_worker(track, comment, &press).await;
        let thread = match &launch {
            Launch::Started(thread) => Some(thread.as_str()),
            Launch::Refused(_) => None,
            Launch::Unsure => {
                if let Some(worker) = self.store.active_worker(&track.id) {
                    self.interrupted
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(Unsettled::new(worker));
                }
                return self.swap(track, Some(text::WORKER_UNSURE_TEXT.to_owned()));
            }
        };
        if let Err(error) = self.store.finish_worker(&press, thread) {
            eprintln!(
                "{}",
                json!({ "event": "track_worker_not_recorded", "track": track.id, "error": error.to_string() })
            );
        }
        let backend = self.agents().map_or(Backend::Bb, |agents| agents.backend());
        let note = match launch {
            Launch::Started(thread) => {
                self.note_track(
                    &track.id,
                    fill(text::WORKER_STARTED_TEXT, &[("thread", &thread)]),
                );
                fill(
                    text::WORKER_STARTED_TEXT,
                    &[("thread", &self.thread_link(&thread, backend))],
                )
            }
            Launch::Refused(reason) => fill(text::WORKER_FAILED_TEXT, &[("reason", &reason)]),
            Launch::Unsure => text::WORKER_UNSURE_TEXT.to_owned(),
        };
        self.swap(track, Some(note))
    }

    fn extra_prompt(&self) -> Option<&str> {
        self.host
            .config
            .tracks
            .as_ref()
            .and_then(|tracks| tracks.worker_prompt.as_deref())
    }

    async fn spawn_worker(&self, track: &Track, comment: Option<&str>, press: &str) -> Launch {
        let Some(agents) = self.agents() else {
            return Launch::Refused(text::WORKER_UNAVAILABLE_TEXT.to_owned());
        };
        if let Err(error) = self.store.note_launch(press, agents.backend(), None) {
            return Launch::Refused(error.to_string());
        }
        match agents.backend() {
            Backend::Bb => self
                .spawn_on_bb(agents, track, comment, press)
                .await
                .map_or_else(Launch::Refused, Launch::Started),
            Backend::Hub => self.spawn_on_hub(agents, track, comment, press).await,
        }
    }

    async fn spawn_on_bb(
        &self,
        agents: &Agents,
        track: &Track,
        comment: Option<&str>,
        press: &str,
    ) -> Result<String, String> {
        let bb = agents.bb();
        let target = bb.pinned_target().await?;
        let child_reasoning = self
            .host
            .config
            .bb
            .as_ref()
            .map_or("low", |bb| bb.child_reasoning_level.as_str());
        let command = child_command(&target, child_reasoning);
        let prompt = worker_prompt(
            track,
            comment,
            Backend::Bb,
            command.as_deref(),
            self.extra_prompt(),
        );
        if prompt.chars().count() > PROMPT_CHARS {
            return Err("prompt is too long".to_owned());
        }
        let started = bb
            .spawn_target(
                &target,
                &super::title::worker_title(track, comment),
                &prompt,
                &worker_key(press),
            )
            .await?;
        started["threadId"]
            .as_str()
            .map(str::to_owned)
            .filter(|thread| !thread.is_empty())
            .ok_or_else(|| "bb returned no thread id".to_owned())
    }

    async fn spawn_on_hub(
        &self,
        agents: &Agents,
        track: &Track,
        comment: Option<&str>,
        press: &str,
    ) -> Launch {
        let target = match agents.pinned_target() {
            Ok(target) => target.to_owned(),
            Err(error) => return Launch::Refused(error.message),
        };
        let prompt = worker_prompt(track, comment, Backend::Hub, None, self.extra_prompt());
        if prompt.len() > MAX_PROMPT_BYTES {
            return Launch::Refused("prompt is too long".to_owned());
        }
        let request = StartWork {
            target: Some(target),
            title: Some(super::title::worker_title(track, comment)),
            text: prompt,
            idempotency_key: worker_key(press),
            ..StartWork::default()
        };
        if let Err(error) = self.store.note_launch(press, Backend::Hub, Some(&request)) {
            return Launch::Refused(error.to_string());
        }
        match agents.launch(request).await {
            Ok(started) => Launch::Started(started.id),
            Err(error) if may_have_started(&error) => Launch::Unsure,
            Err(error) => Launch::Refused(error.message),
        }
    }

    async fn answer_worker(&self, track: &Track, answer: &str) -> Pressed {
        let Some(mut worker) = self
            .store
            .active_worker(&track.id)
            .filter(|worker| worker.state == WorkerState::Asking)
        else {
            return self.swap(track, Some(text::WORKER_NOT_ASKING_TEXT.to_owned()));
        };
        let work = match self.work_of(&worker) {
            Ok(work) => work,
            Err(error) => return Pressed::Notice(error.message),
        };
        let message = SendWork {
            id: worker.thread.clone(),
            text: answer.trim().to_owned(),
            idempotency_key: format!("track-answer-{}-{}", worker.press, worker.handled),
        };
        match work.send(message).await {
            Ok(sent) => {
                worker.cursor = sent.cursor.max(worker.handled);
                worker.state = WorkerState::Running;
                let _saved = self.store.update_worker(&worker);
                self.change_track(
                    &track.id,
                    TrackChange {
                        status: TrackStatus::InProgress,
                        next_step: text::WORKER_RUNNING_NEXT.to_owned(),
                        note: fill(text::WORKER_ANSWER_NOTE, &[("text", &one_line(answer))]),
                    },
                );
                self.swap(track, Some(text::WORKER_ANSWERED_TEXT.to_owned()))
            }
            Err(error) => self.swap(
                track,
                Some(fill(
                    text::WORKER_ANSWER_FAILED_TEXT,
                    &[("reason", &error.message)],
                )),
            ),
        }
    }

    async fn stop_worker(&self, track: &Track) -> Pressed {
        let Some(mut worker) = self.store.active_worker(&track.id) else {
            return self.swap(track, None);
        };
        let stopped = match self.work_of(&worker) {
            Ok(work) if worker.backend == Backend::Hub => work.stop(&worker.thread).await.map(drop),
            Ok(_) => self.stop_tree(&worker.thread).await,
            Err(error) => Err(error),
        };
        match stopped {
            Ok(()) => {
                worker.state = WorkerState::Stopped;
                let _saved = self.store.update_worker(&worker);
                self.note_track(&track.id, text::WORKER_STOPPED_TEXT.to_owned());
                self.swap(track, Some(text::WORKER_STOPPED_TEXT.to_owned()))
            }
            Err(error) => self.swap(
                track,
                Some(fill(
                    text::WORKER_STOP_FAILED_TEXT,
                    &[("reason", &error.message)],
                )),
            ),
        }
    }

    fn work_of(&self, worker: &Worker) -> Result<&dyn AgentWork, WorkError> {
        let agents = self
            .agents()
            .ok_or_else(|| WorkError::new("unset", text::WORKER_UNAVAILABLE_TEXT))?;
        match worker.backend {
            Backend::Bb => Ok(agents.bb()),
            Backend::Hub => agents.hub().map(|work| work as &dyn AgentWork),
        }
    }

    async fn stop_tree(&self, thread: &str) -> Result<(), WorkError> {
        let Some(agents) = self.agents() else {
            return Err(WorkError::new("unset", text::WORKER_UNAVAILABLE_TEXT));
        };
        let stopped = agents.bb().stop_tree(thread).await;
        stopped
            .map(drop)
            .map_err(|message| WorkError::new("refused", message))
    }

    pub async fn watch_workers(&self) -> usize {
        let Some(agents) = self.agents().cloned() else {
            return 0;
        };
        let mut changed = self.settle_interrupted(&agents).await;
        for worker in self.store.watched_workers().unwrap_or_default() {
            if self.watch_worker(worker).await {
                changed += 1;
            }
        }
        changed
    }

    async fn settle(&self, agents: &Agents, worker: &Worker, last: bool) -> Settled {
        let interrupted = fill(
            text::WORKER_INTERRUPTED_TEXT,
            &[("place", place(worker.backend))],
        );
        if worker.backend == Backend::Bb {
            return match agents.bb().spawned_thread(&worker_key(&worker.press)).await {
                Ok(Some(thread)) => Settled::Started(thread),
                Ok(None) => Settled::Not(interrupted),
                Err(_) => Settled::Later,
            };
        }
        let Some(launch) = worker.launch.clone() else {
            return Settled::Not(text::WORKER_NOT_SENT_TEXT.to_owned());
        };
        match agents.launch(launch).await {
            Ok(started) => Settled::Started(started.id),
            Err(error) if may_pass(&error) && !last => Settled::Later,
            Err(error) => Settled::Not(format!("{interrupted} {}", error.message)),
        }
    }

    fn unsettled(&self) -> Vec<(Worker, bool)> {
        self.interrupted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter_mut()
            .map(|left| {
                left.tries += 1;
                (left.worker.clone(), left.tries >= SETTLE_TRIES)
            })
            .collect()
    }

    async fn settle_interrupted(&self, agents: &Agents) -> usize {
        let mut settled = 0;
        for (worker, last) in self.unsettled() {
            let (thread, note) = match self.settle(agents, &worker, last).await {
                Settled::Later => continue,
                Settled::Started(thread) => {
                    let note = fill(text::WORKER_STARTED_TEXT, &[("thread", &thread)]);
                    (Some(thread), note)
                }
                Settled::Not(note) => (None, note),
            };
            if self
                .store
                .finish_worker(&worker.press, thread.as_deref())
                .is_err()
            {
                continue;
            }
            self.interrupted
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|left| left.worker.press != worker.press);
            self.note_track(&worker.track, note);
            self.reshow(&worker.track).await;
            settled += 1;
        }
        settled
    }

    async fn lose_worker(&self, mut worker: Worker, reason: &str) -> bool {
        worker.state = WorkerState::Gone;
        let _saved = self.store.update_worker(&worker);
        let next = fill(text::WORKER_LOST_NEXT, &[("reason", reason)]);
        self.change_track(
            &worker.track,
            TrackChange {
                status: TrackStatus::WaitingMe,
                next_step: next.clone(),
                note: next,
            },
        );
        self.reshow(&worker.track).await
    }

    async fn compact_idle(&self, worker: &Worker) {
        let Some(bb) = &self.host.config.bb else {
            return;
        };
        let wanted = bb.worker_compaction.enabled
            && worker.backend == Backend::Bb
            && worker.state != WorkerState::Blocked;
        if let Some(agents) = self.agents().filter(|_| wanted) {
            let percent = bb.worker_compaction.context_percent;
            let _compacted = agents.bb().compact(&worker.thread, percent).await;
        }
    }

    async fn watch_worker(&self, mut worker: Worker) -> bool {
        let result = match self.work_of(&worker) {
            Ok(work) => work.result(&worker.thread, worker.cursor).await,
            Err(error) => Err(error),
        };
        let result = match result {
            Ok(result) => result,
            Err(error) if is_access_closed(&error) => {
                return self.lose_worker(worker, &error.message).await;
            }
            Err(error) if is_gone(&error) => {
                worker.state = WorkerState::Gone;
                let _saved = self.store.update_worker(&worker);
                self.note_track(
                    &worker.track,
                    fill(text::WORKER_GONE_NOTE, &[("thread", &worker.thread)]),
                );
                return self.reshow(&worker.track).await;
            }
            Err(_) => return false,
        };
        if result.state == WorkState::Running && worker.state == WorkerState::Blocked {
            worker.state = WorkerState::Running;
            let _saved = self.store.update_worker(&worker);
            return false;
        }
        let Some(change) = turn_change(&mut worker, &result) else {
            if result.state == WorkState::Finished {
                self.compact_idle(&worker).await;
            }
            return false;
        };
        let _saved = self.store.update_worker(&worker);
        self.change_track(&worker.track, change);
        let waiting = matches!(worker.state, WorkerState::Asking | WorkerState::Blocked);
        if self.is_closed(&worker.track) && !waiting {
            return false;
        }
        self.reshow(&worker.track).await
    }

    async fn reshow(&self, track_id: &str) -> bool {
        match self.store.get(track_id) {
            Ok(track) => self.show(&track, None).await.is_some(),
            Err(_) => false,
        }
    }

    pub fn spawn_monitor(self: Arc<Self>, interval: Duration, stop: CancellationToken) {
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = stop.cancelled() => return,
                    () = tokio::time::sleep(interval) => {}
                }
                self.watch_workers().await;
            }
        });
    }
}

fn turn_change(worker: &mut Worker, result: &WorkResult) -> Option<TrackChange> {
    match &result.state {
        WorkState::WaitsForOwner if worker.state != WorkerState::Blocked => {
            worker.state = WorkerState::Blocked;
            let next = fill(
                text::WORKER_BLOCKED_NEXT,
                &[("place", place(worker.backend))],
            );
            Some(owner_change(&next))
        }
        WorkState::Failed => {
            worker.state = WorkerState::Failed;
            let text = Some(result.text.as_str()).filter(|text| !text.trim().is_empty());
            let reason = result.detail["speech"].as_str().or(text).unwrap_or("error");
            Some(failed_change(&one_line(reason)))
        }
        WorkState::Other(state) if state == "stopped" && worker.backend == Backend::Hub => {
            worker.state = WorkerState::Stopped;
            Some(owner_change(text::WORKER_ENDED_NEXT))
        }
        WorkState::Finished => {
            worker.handled = result.cursor.filter(|turn| *turn > worker.handled)?;
            Some(finished_change(worker, result))
        }
        _ => None,
    }
}

fn finished_change(worker: &mut Worker, result: &WorkResult) -> TrackChange {
    let answer = result_text(result);
    if result.detail["truncated"] == true && !is_marked(answer) {
        worker.state = WorkerState::Done;
        return owner_change(text::WORKER_CUT_NEXT);
    }
    let Some(report) = parse_report(answer) else {
        worker.state = WorkerState::Done;
        return silent_change();
    };
    report_change(worker, report)
}

fn owner_change(next: &str) -> TrackChange {
    TrackChange {
        status: TrackStatus::WaitingMe,
        next_step: next.to_owned(),
        note: next.to_owned(),
    }
}

fn silent_change() -> TrackChange {
    TrackChange {
        status: TrackStatus::WaitingMe,
        next_step: text::WORKER_SILENT_NEXT.to_owned(),
        note: text::WORKER_SILENT_NOTE.to_owned(),
    }
}

fn failed_change(reason: &str) -> TrackChange {
    TrackChange {
        status: TrackStatus::WaitingMe,
        next_step: fill(text::WORKER_FAILED_NEXT, &[("text", reason)]),
        note: fill(text::WORKER_FAILED_NOTE, &[("text", reason)]),
    }
}

fn report_change(worker: &mut Worker, report: Report) -> TrackChange {
    match report {
        Report::Ask(question) => {
            worker.state = WorkerState::Asking;
            TrackChange {
                status: TrackStatus::WaitingMe,
                note: fill(text::WORKER_ASK_NOTE, &[("text", &question)]),
                next_step: question,
            }
        }
        Report::Review(result) => {
            worker.state = WorkerState::Done;
            TrackChange {
                status: TrackStatus::WaitingMe,
                note: fill(text::WORKER_REVIEW_NOTE, &[("text", &result)]),
                next_step: result,
            }
        }
        Report::Done(result) => {
            worker.state = WorkerState::Done;
            TrackChange {
                status: TrackStatus::WaitingMe,
                next_step: fill(text::WORKER_DONE_NEXT, &[("text", &result)]),
                note: fill(text::WORKER_DONE_NOTE, &[("text", &result)]),
            }
        }
        Report::Failed(reason) => {
            worker.state = WorkerState::Failed;
            failed_change(&reason)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Report, parse_report};

    #[test]
    fn reports_come_from_the_last_marker_line() {
        assert_eq!(
            parse_report("work\nTRACK-ASK: Which branch?\n\u{1F50A} Нужен ответ?"),
            Some(Report::Ask("Which branch?".into()))
        );
        assert_eq!(
            parse_report("TRACK-ASK: old\n**TRACK-REVIEW: PR https://git.example.org/pr/1**"),
            Some(Report::Review("PR https://git.example.org/pr/1".into()))
        );
        assert_eq!(
            parse_report("done\nTRACK-DONE: merged"),
            Some(Report::Done("merged".into()))
        );
        assert_eq!(
            parse_report("TRACK-FAILED: no access"),
            Some(Report::Failed("no access".into()))
        );
        assert_eq!(
            parse_report("I need the release date.\n"),
            Some(Report::Ask("I need the release date.".into()))
        );
        assert_eq!(parse_report("  \n"), None);
    }
}
