use hub_protocol::contract::MAX_TASK_RESULT_CHARS;
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};

use super::client::Tool;
use super::reply::unix_ms;
use super::{
    Activity, Answer, Credentials, Launch, ProjectId, Prompt, RunId, RunReader, Scope, T3Client,
    T3Error, ThreadId, ThreadReader, ThreadRunner, ThreadState, WaitKind,
};

const PAGE: usize = 100;
const MAX_PAGES: usize = 50;
const LIVE: [&str; 5] = ["queued", "preparing", "starting", "running", "waiting"];
const RUNS_AFTER_A_TURN: usize = 5;
const ANSWER_ITEMS: usize = 20;
const ANSWER_UNITS: usize = 2 * MAX_TASK_RESULT_CHARS + 1;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadPage {
    threads: Vec<ThreadRow>,
    next_cursor: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadRow {
    thread_id: String,
    #[serde(default)]
    waiting_for_input: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadPageOfItems {
    thread: ThreadDetail,
    items: Vec<TimelineItem>,
    #[serde(default)]
    recent_runs: Vec<RunRow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunRow {
    run_id: String,
    started_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadDetail {
    project_id: String,
    runtime_mode: Value,
    status: String,
    run_count: u64,
    pending_request_count: u64,
    #[serde(default)]
    pending_question_request_ids: Vec<IgnoredAny>,
    updated_at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TimelineItem {
    position: u64,
    r#type: String,
    text: Option<String>,
    #[serde(default)]
    text_truncated: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadReference {
    thread_id: String,
}

impl<C: Credentials> T3Client<C> {
    async fn read(
        &self,
        thread: &ThreadId,
        runs: usize,
        items: usize,
        units: usize,
    ) -> Result<ThreadPageOfItems, T3Error> {
        let arguments = json!({
            "threadId": thread.as_str(),
            "view": "messages",
            "limit": items,
            "runLimit": runs,
            "maxCharsPerItem": units,
        });
        self.call(Tool::Read, arguments).await
    }
}

impl<C: Credentials> ThreadReader for T3Client<C> {
    async fn waiting(&self) -> Result<Vec<ThreadId>, T3Error> {
        let mut waiting = Vec::new();
        let mut cursor = 0;
        for _ in 0..MAX_PAGES {
            let arguments = json!({
                "allProjects": true,
                "includeSubagents": true,
                "statuses": LIVE,
                "limit": PAGE,
                "cursor": cursor,
            });
            let page: ThreadPage = self.call(Tool::List, arguments).await?;
            for row in page.threads.iter().filter(|row| row.waiting_for_input) {
                waiting.push(ThreadId::parse(&row.thread_id).ok_or(T3Error::Unexpected)?);
            }
            match page.next_cursor {
                Some(next) if next > cursor => cursor = next,
                Some(_) => return Err(T3Error::Unexpected),
                None => return Ok(waiting),
            }
        }
        Err(T3Error::Unexpected)
    }

    async fn state(&self, thread: &ThreadId) -> Result<ThreadState, T3Error> {
        self.read(thread, 1, 1, 1).await?.thread.state()
    }
}

impl<C: Credentials> RunReader for T3Client<C> {
    async fn started_at_ms(&self, thread: &ThreadId, run: &RunId) -> Result<Option<i64>, T3Error> {
        let page = self.read(thread, RUNS_AFTER_A_TURN, 1, 1).await?;
        page.recent_runs
            .iter()
            .find(|row| row.run_id == run.as_str())
            .and_then(|row| row.started_at.as_deref())
            .map(|started| unix_ms(started).ok_or(T3Error::Unexpected))
            .transpose()
    }
}

impl ThreadDetail {
    fn state(&self) -> Result<ThreadState, T3Error> {
        let activity = match self.status.as_str() {
            "queued" | "preparing" | "starting" | "running" | "waiting" => Activity::Running,
            "idle" if self.run_count == 0 => Activity::Running,
            "idle" | "completed" => Activity::Finished,
            "failed" => Activity::Failed,
            "interrupted" | "cancelled" | "rolled_back" => Activity::Stopped,
            _ => return Err(T3Error::Unexpected),
        };
        let waits = if self.pending_request_count == 0 {
            None
        } else if self.pending_question_request_ids.is_empty() {
            Some(WaitKind::Approval)
        } else {
            Some(WaitKind::Question)
        };
        Ok(ThreadState {
            activity,
            waits,
            updated_at_ms: unix_ms(&self.updated_at).ok_or(T3Error::Unexpected)?,
        })
    }
}

impl<C: Credentials> ThreadRunner for T3Client<C> {
    async fn launch(&self, launch: &Launch) -> Result<ThreadId, T3Error> {
        let options: Vec<_> = launch
            .effort
            .iter()
            .map(|(id, value)| json!({ "id": id, "value": value }))
            .collect();
        let arguments = json!({
            "projectId": launch.project.as_str(),
            "title": launch.title.expose(),
            "modelSelection": {
                "instanceId": launch.provider,
                "model": launch.model,
                "options": options,
            },
            "runtimeMode": launch.mode.as_str(),
            "workspaceStrategy": { "type": if launch.own_worktree { "worktree" } else { "root" } },
            "message": launch.prompt.expose(),
            "clientRequestId": launch.request,
        });
        let launched: ThreadReference = self.call(Tool::Launch, arguments).await?;
        ThreadId::parse(&launched.thread_id).ok_or(T3Error::Unexpected)
    }

    async fn find(&self, request: &str) -> Result<Option<ThreadId>, T3Error> {
        let arguments = json!({
            "allProjects": true,
            "clientRequestId": request,
            "limit": 1,
        });
        let page: ThreadPage = self.call(Tool::List, arguments).await?;
        page.threads
            .first()
            .map(|row| ThreadId::parse(&row.thread_id).ok_or(T3Error::Unexpected))
            .transpose()
    }

    async fn scope(&self, thread: &ThreadId) -> Result<Scope, T3Error> {
        let detail = self.read(thread, 1, 1, 1).await?.thread;
        Ok(Scope {
            project: ProjectId::parse(&detail.project_id).ok_or(T3Error::Unexpected)?,
            mode: serde_json::from_value(detail.runtime_mode).ok(),
        })
    }

    async fn answer(&self, thread: &ThreadId) -> Result<Option<Answer>, T3Error> {
        let page = self.read(thread, 1, ANSWER_ITEMS, ANSWER_UNITS).await?;
        Ok(last_answer(page.items))
    }

    async fn stop(&self, thread: &ThreadId) -> Result<(), T3Error> {
        let arguments = json!({ "threadId": thread.as_str(), "stop": true });
        self.call::<IgnoredAny>(Tool::Interrupt, arguments)
            .await
            .map(drop)
    }

    async fn send(&self, thread: &ThreadId, text: &Prompt, request: &str) -> Result<(), T3Error> {
        let arguments = json!({
            "threadId": thread.as_str(),
            "message": text.expose(),
            "mode": "queue",
            "clientRequestId": request,
        });
        self.call::<IgnoredAny>(Tool::Send, arguments)
            .await
            .map(drop)
    }

    fn session(&self) -> Option<i64> {
        self.credentials.current().map(|token| token.session)
    }
}

fn last_answer(items: Vec<TimelineItem>) -> Option<Answer> {
    let last = items
        .into_iter()
        .filter(|item| matches!(item.r#type.as_str(), "user_message" | "assistant_message"))
        .max_by_key(|item| item.position)?;
    if last.r#type != "assistant_message" {
        return None;
    }
    let full = last.text?;
    let text: String = full.chars().take(MAX_TASK_RESULT_CHARS).collect();
    Some(Answer {
        truncated: last.text_truncated || text.len() < full.len(),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(position: u64, kind: &str, text: &str) -> TimelineItem {
        TimelineItem {
            position,
            r#type: kind.to_owned(),
            text: Some(text.to_owned()),
            text_truncated: false,
        }
    }

    fn detail(status: &str, runs: u64, pending: u64, questions: usize) -> ThreadDetail {
        ThreadDetail {
            project_id: "p".to_owned(),
            runtime_mode: json!("auto"),
            status: status.to_owned(),
            run_count: runs,
            pending_request_count: pending,
            pending_question_request_ids: vec![IgnoredAny; questions],
            updated_at: "1970-01-01T00:00:01Z".to_owned(),
        }
    }

    #[test]
    fn an_answer_is_the_last_word_of_the_agent_and_is_cut_by_characters() {
        let long = "\u{1f600}".repeat(MAX_TASK_RESULT_CHARS + 1);
        let answer = last_answer(vec![
            item(3, "assistant_message", &long),
            item(1, "user_message", "question"),
            item(2, "assistant_message", "early"),
        ])
        .expect("answer");
        assert_eq!(answer.text.chars().count(), MAX_TASK_RESULT_CHARS);
        assert!(answer.truncated);
        let waiting = last_answer(vec![
            item(1, "assistant_message", "old"),
            item(2, "user_message", "new"),
        ]);
        assert!(waiting.is_none());
    }

    #[test]
    fn a_pending_request_is_an_approval_unless_it_is_a_question() {
        let waits = |pending, questions| {
            detail("running", 1, pending, questions)
                .state()
                .expect("state")
                .waits
        };
        assert_eq!(waits(0, 0), None);
        assert_eq!(waits(1, 0), Some(WaitKind::Approval));
        assert_eq!(waits(1, 1), Some(WaitKind::Question));
    }

    #[test]
    fn a_thread_without_a_run_has_not_finished_and_unknown_states_are_errors() {
        let activity = |status, runs| detail(status, runs, 0, 0).state().map(|s| s.activity);
        assert_eq!(activity("idle", 0), Ok(Activity::Running));
        assert_eq!(activity("idle", 1), Ok(Activity::Finished));
        assert_eq!(activity("cancelled", 1), Ok(Activity::Stopped));
        assert_eq!(activity("dreaming", 1), Err(T3Error::Unexpected));
    }
}
