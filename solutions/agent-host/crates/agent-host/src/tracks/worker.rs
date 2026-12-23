use std::sync::Arc;
use std::sync::PoisonError;
use std::time::Duration;

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::store::{Track, TrackStatus, Upsert, Worker, WorkerState};
use super::{Tracks, shown_title, text};
use crate::bb_tools::{BbTools, Target};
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
    children: Option<&str>,
    extra: Option<&str>,
) -> String {
    let line = |template: &str, value: &str| fill(template, &[("value", value)]);
    let mut lines = vec![
        text::WORKER_PROMPT.to_owned(),
        String::new(),
        text::WORKER_REPORT_RULES.to_owned(),
        String::new(),
        children.map_or_else(
            || text::WORKER_NO_CHILD_RULES.to_owned(),
            |command| fill(text::WORKER_CHILD_RULES, &[("command", command)]),
        ),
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

fn result_text(result: &Value) -> String {
    result["tail"]
        .as_str()
        .or_else(|| result["text"].as_str())
        .unwrap_or_default()
        .to_owned()
}

fn worker_key(press: &str) -> String {
    format!("track-worker-{press}")
}

fn is_gone(error: &str) -> bool {
    error.starts_with("thread_not_found") || error.contains("not found")
}

struct TrackChange {
    status: TrackStatus,
    next_step: String,
    note: String,
}

impl Tracks {
    fn tools(&self) -> Option<&Arc<BbTools>> {
        self.host.bb.get()
    }

    fn thread_link(&self, thread: &str) -> String {
        self.host
            .config
            .bb
            .as_ref()
            .and_then(|bb| bb.thread_url.as_deref())
            .map_or_else(
                || thread.to_owned(),
                |template| crate::markup::link(thread, &template.replace("{id}", thread)),
            )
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
            &[("thread", &self.thread_link(&worker.thread))],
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
        let outcome = self.spawn_worker(track, comment, &press).await;
        let thread = outcome.as_ref().ok().map(String::as_str);
        if let Err(error) = self.store.finish_worker(&press, thread) {
            eprintln!(
                "{}",
                json!({ "event": "track_worker_not_recorded", "track": track.id, "error": error.to_string() })
            );
        }
        let note = match outcome {
            Ok(thread) => {
                self.note_track(
                    &track.id,
                    fill(text::WORKER_STARTED_TEXT, &[("thread", &thread)]),
                );
                fill(
                    text::WORKER_STARTED_TEXT,
                    &[("thread", &self.thread_link(&thread))],
                )
            }
            Err(reason) => fill(text::WORKER_FAILED_TEXT, &[("reason", &reason)]),
        };
        self.swap(track, Some(note))
    }

    async fn spawn_worker(
        &self,
        track: &Track,
        comment: Option<&str>,
        press: &str,
    ) -> Result<String, String> {
        let tools = self
            .tools()
            .ok_or_else(|| text::WORKER_UNAVAILABLE_TEXT.to_owned())?;
        let target = tools.pinned_target().await?;
        let child_reasoning = self
            .host
            .config
            .bb
            .as_ref()
            .map_or("low", |bb| bb.child_reasoning_level.as_str());
        let command = child_command(&target, child_reasoning);
        let extra = self
            .host
            .config
            .tracks
            .as_ref()
            .and_then(|tracks| tracks.worker_prompt.as_deref());
        let prompt = worker_prompt(track, comment, command.as_deref(), extra);
        if prompt.chars().count() > PROMPT_CHARS {
            return Err("prompt is too long".to_owned());
        }
        let started = tools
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

    async fn answer_worker(&self, track: &Track, answer: &str) -> Pressed {
        let Some(mut worker) = self
            .store
            .active_worker(&track.id)
            .filter(|worker| worker.state == WorkerState::Asking)
        else {
            return self.swap(track, Some(text::WORKER_NOT_ASKING_TEXT.to_owned()));
        };
        let Some(tools) = self.tools() else {
            return Pressed::Notice(text::WORKER_UNAVAILABLE_TEXT.to_owned());
        };
        let key = format!("track-answer-{}-{}", worker.press, worker.handled);
        match tools.send(&worker.thread, answer.trim(), &key).await {
            Ok(sent) => {
                worker.cursor = sent["afterSeq"].as_i64().unwrap_or(worker.handled);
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
            Err(reason) => self.swap(
                track,
                Some(fill(
                    text::WORKER_ANSWER_FAILED_TEXT,
                    &[("reason", &reason)],
                )),
            ),
        }
    }

    async fn stop_worker(&self, track: &Track) -> Pressed {
        let Some(mut worker) = self.store.active_worker(&track.id) else {
            return self.swap(track, None);
        };
        let Some(tools) = self.tools() else {
            return Pressed::Notice(text::WORKER_UNAVAILABLE_TEXT.to_owned());
        };
        match tools.stop_tree(&worker.thread).await {
            Ok(_) => {
                worker.state = WorkerState::Stopped;
                let _saved = self.store.update_worker(&worker);
                self.note_track(&track.id, text::WORKER_STOPPED_TEXT.to_owned());
                self.swap(track, Some(text::WORKER_STOPPED_TEXT.to_owned()))
            }
            Err(reason) => self.swap(
                track,
                Some(fill(text::WORKER_STOP_FAILED_TEXT, &[("reason", &reason)])),
            ),
        }
    }

    pub async fn watch_workers(&self) -> usize {
        let Some(tools) = self.tools().cloned() else {
            return 0;
        };
        let compaction = self
            .host
            .config
            .bb
            .as_ref()
            .map(|bb| bb.worker_compaction.clone())
            .unwrap_or_default();
        let mut changed = self.settle_interrupted(&tools).await;
        for worker in self.store.watched_workers().unwrap_or_default() {
            if self.watch_worker(&tools, worker, &compaction).await {
                changed += 1;
            }
        }
        changed
    }

    async fn settle_interrupted(&self, tools: &BbTools) -> usize {
        let interrupted = self
            .interrupted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut settled = 0;
        for worker in interrupted {
            let Ok(thread) = tools.spawned_thread(&worker_key(&worker.press)).await else {
                continue;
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
                .retain(|left| left.press != worker.press);
            let note = thread.map_or_else(
                || text::WORKER_INTERRUPTED_TEXT.to_owned(),
                |thread| fill(text::WORKER_STARTED_TEXT, &[("thread", &thread)]),
            );
            self.note_track(&worker.track, note);
            self.reshow(&worker.track).await;
            settled += 1;
        }
        settled
    }

    async fn watch_worker(
        &self,
        tools: &BbTools,
        mut worker: Worker,
        compaction: &crate::config::WorkerCompaction,
    ) -> bool {
        let result = match tools.turn_result(&worker.thread, worker.cursor).await {
            Ok(result) => result,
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
        let idle = result["status"] == "idle";
        let change =
            match result["status"].as_str().unwrap_or_default() {
                "waiting_input" if worker.state != WorkerState::Blocked => {
                    worker.state = WorkerState::Blocked;
                    Some(TrackChange {
                        status: TrackStatus::WaitingMe,
                        next_step: text::WORKER_BLOCKED_NEXT.to_owned(),
                        note: text::WORKER_BLOCKED_NEXT.to_owned(),
                    })
                }
                "running" if worker.state == WorkerState::Blocked => {
                    worker.state = WorkerState::Running;
                    let _saved = self.store.update_worker(&worker);
                    None
                }
                "failed" => {
                    worker.state = WorkerState::Failed;
                    let reason = one_line(
                        result["speech"]
                            .as_str()
                            .or_else(|| result["text"].as_str())
                            .unwrap_or("error"),
                    );
                    Some(failed_change(&reason))
                }
                "idle" => match result["completedSeq"].as_i64() {
                    Some(seq) if seq > worker.handled => {
                        worker.handled = seq;
                        let report = parse_report(&result_text(&result));
                        if report.is_none() {
                            worker.state = WorkerState::Done;
                        }
                        Some(report.map_or_else(silent_change, |report| {
                            report_change(&mut worker, report)
                        }))
                    }
                    _ => None,
                },
                _ => None,
            };
        let Some(change) = change else {
            if idle && compaction.enabled && worker.state != WorkerState::Blocked {
                let _compacted = tools
                    .compact(&worker.thread, compaction.context_percent)
                    .await;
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
