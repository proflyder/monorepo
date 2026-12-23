use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::runner::{
    BoxFuture, Capabilities, Event, FailureKind, Runner, RunnerCommand, RunnerError, SessionHandle,
    SessionId, SessionSpec, TurnInput, TurnStream, Usage,
};
use crate::sessions::SessionTable;

pub const STATUS_COMMAND: &str = "status";
pub const HOLD_PROMPT: &str = "hold";
pub const TOOL_PROMPT: &str = "use a tool";
const HOLD_LIMIT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
pub enum FakeReply {
    Text(String),
    After(Arc<tokio::sync::Notify>, String),
    Events(Vec<Event>),
    Open(Vec<Event>),
    Hang,
    FailBeforeInit(String),
}

pub struct FakeRunner {
    sessions: Arc<SessionTable>,
    replies: Mutex<VecDeque<FakeReply>>,
    prompts: Mutex<Vec<String>>,
    channels: Mutex<Vec<String>>,
    compacted: Mutex<Vec<SessionId>>,
    refuse_compaction: std::sync::atomic::AtomicBool,
    prompt: Mutex<Option<String>>,
    recycled: std::sync::atomic::AtomicUsize,
}

impl FakeRunner {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            sessions: Arc::default(),
            replies: Mutex::default(),
            prompts: Mutex::default(),
            channels: Mutex::default(),
            compacted: Mutex::default(),
            refuse_compaction: std::sync::atomic::AtomicBool::new(false),
            prompt: Mutex::default(),
            recycled: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    pub fn set_prompt_fingerprint(&self, fingerprint: &str) {
        *self.prompt.lock().unwrap_or_else(PoisonError::into_inner) = Some(fingerprint.to_owned());
    }

    pub fn refuse_compaction(&self, refuse: bool) {
        self.refuse_compaction
            .store(refuse, std::sync::atomic::Ordering::SeqCst);
    }

    fn fingerprint(&self) -> Option<String> {
        self.prompt
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn script(&self, reply: FakeReply) {
        self.replies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(reply);
    }

    #[must_use]
    pub fn unclaimed_replies(&self) -> usize {
        self.replies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    #[must_use]
    pub fn channels(&self) -> Vec<String> {
        self.channels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[must_use]
    pub fn compacted(&self) -> Vec<SessionId> {
        self.compacted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[must_use]
    pub fn recycled(&self) -> usize {
        self.recycled.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[must_use]
    pub fn prompts(&self) -> Vec<String> {
        self.prompts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

async fn scripted(
    sender: crate::runner::TurnSender,
    reply: FakeReply,
    cancel: tokio_util::sync::CancellationToken,
) {
    let events = match reply {
        FakeReply::Text(text) => vec![Event::Completed { text, usage: None }],
        FakeReply::After(gate, text) => {
            gate.notified().await;
            vec![Event::Completed { text, usage: None }]
        }
        FakeReply::Events(events) => events,
        FakeReply::Open(events) => {
            for event in events {
                let _ = sender.send(event).await;
            }
            cancel.cancelled().await;
            vec![Event::failed(FailureKind::Cancelled, "turn cancelled")]
        }
        FakeReply::FailBeforeInit(message) => vec![Event::failed(FailureKind::Agent, message)],
        FakeReply::Hang => {
            cancel.cancelled().await;
            vec![Event::failed(FailureKind::Cancelled, "turn cancelled")]
        }
    };
    for event in events {
        let _ = sender.send(event).await;
    }
}

impl Runner for FakeRunner {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume: true,
            streaming: true,
            warm_process: false,
            mcp: false,
            tool_allowlist: false,
            cancel: true,
            caller_session_id: true,
            commands: true,
        }
    }

    fn commands(&self, _channel: &str) -> Vec<RunnerCommand> {
        vec![RunnerCommand {
            name: STATUS_COMMAND.to_owned(),
            description: STATUS_COMMAND.to_owned(),
        }]
    }

    fn command(
        &self,
        id: SessionId,
        name: String,
        args: String,
    ) -> BoxFuture<'_, Result<String, RunnerError>> {
        Box::pin(async move {
            if name != STATUS_COMMAND {
                return Err(RunnerError::UnknownCommand(name));
            }
            let _guard = self.sessions.begin_turn(&id)?;
            Ok(format!("fake {name}: {args}").trim_end().to_owned())
        })
    }

    fn prompt_fingerprint(&self, _channel: &str) -> Option<String> {
        self.fingerprint()
    }

    fn compact(&self, id: SessionId) -> BoxFuture<'_, Result<(), RunnerError>> {
        Box::pin(async move {
            let _guard = self.sessions.begin_turn(&id)?;
            if self
                .refuse_compaction
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                return Err(RunnerError::Command("refused".to_owned()));
            }
            self.compacted
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(id);
            Ok(())
        })
    }

    fn start(&self, spec: SessionSpec) -> BoxFuture<'_, Result<SessionHandle, RunnerError>> {
        Box::pin(async move { self.sessions.start(&spec) })
    }

    fn resume(&self, handle: SessionHandle) -> BoxFuture<'_, Result<SessionHandle, RunnerError>> {
        Box::pin(async move { Ok(self.sessions.resume(handle)) })
    }

    fn session(&self, id: &SessionId) -> Option<SessionHandle> {
        self.sessions.get(id)
    }

    fn turn(
        &self,
        id: SessionId,
        input: TurnInput,
    ) -> BoxFuture<'_, Result<TurnStream, RunnerError>> {
        Box::pin(async move {
            let mut guard = self.sessions.queue_turn(&id, HOLD_LIMIT).await?;
            if !guard.handle.established {
                guard.prompted(self.fingerprint());
            }
            let (sender, stream) = TurnStream::channel();
            let prompt = input.render();
            self.channels
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(
                    input
                        .channel
                        .clone()
                        .unwrap_or_else(|| guard.handle.channel.clone()),
                );
            self.prompts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(prompt.clone());
            let reply = self
                .replies
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front();
            if let Some(reply) = reply {
                tokio::spawn(async move {
                    let cancel = guard.cancel.clone();
                    if !matches!(reply, FakeReply::FailBeforeInit(_)) {
                        guard.established(None);
                    }
                    scripted(sender, reply, cancel).await;
                    drop(guard);
                });
                return Ok(stream);
            }
            tokio::spawn(async move {
                let terminal = if prompt.contains(HOLD_PROMPT) {
                    tokio::select! {
                        () = guard.cancel.cancelled() => Event::failed(FailureKind::Cancelled, "turn cancelled"),
                        () = tokio::time::sleep(HOLD_LIMIT) => Event::failed(FailureKind::Timeout, "turn timed out"),
                    }
                } else {
                    if prompt.contains(TOOL_PROMPT) {
                        let _ = sender
                            .send(Event::ToolStarted {
                                id: "fake-1".into(),
                                name: "fake_tool".into(),
                            })
                            .await;
                        let _ = sender
                            .send(Event::ToolCompleted {
                                id: "fake-1".into(),
                                name: "fake_tool".into(),
                                ok: true,
                            })
                            .await;
                    }
                    let resumed = if guard.handle.established {
                        "resumed"
                    } else {
                        "new"
                    };
                    let text = format!("{resumed}: {prompt}");
                    let _ = sender
                        .send(Event::TextDelta {
                            text: format!("{resumed}: "),
                        })
                        .await;
                    let _ = sender
                        .send(Event::TextDelta {
                            text: prompt.clone(),
                        })
                        .await;
                    Event::Completed {
                        text,
                        usage: Some(Usage {
                            input_tokens: 1,
                            output_tokens: 1,
                            ..Usage::default()
                        }),
                    }
                };
                guard.established(None);
                drop(guard);
                let _ = sender.send(terminal).await;
            });
            Ok(stream)
        })
    }

    fn cancel(&self, id: SessionId) -> BoxFuture<'_, Result<bool, RunnerError>> {
        Box::pin(async move { self.sessions.cancel(&id) })
    }

    fn forget(&self, id: SessionId) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.sessions.forget(&id) })
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.sessions.cancel_all() })
    }

    fn recycle(&self) -> BoxFuture<'_, usize> {
        Box::pin(async move {
            self.recycled
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            0
        })
    }
}
