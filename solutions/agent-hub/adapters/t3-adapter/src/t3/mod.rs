mod client;
pub(crate) mod http;
mod model;
mod origin;
mod projects;
mod reply;
mod sse;
mod subscription;
mod threads;

use std::future::Future;

pub use client::{Credentials, T3Client};
pub use model::{
    AccessToken, Activity, Answer, Detail, EventId, FeedItem, Launch, Milestone, Mode, Project,
    ProjectId, Prompt, RequestId, RunId, Scope, ThreadId, ThreadState, Topic, WaitKind,
};
pub use origin::{Origin, OriginError};
pub use sse::{SseError, SseParser};
pub use subscription::McpSubscription;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum T3Error {
    #[error("the request did not reach T3 Code")]
    NotSent,
    #[error("T3 Code did not accept the token")]
    Unauthorized,
    #[error("T3 Code refused the call")]
    Refused,
    #[error("the connection ended before the answer")]
    Interrupted,
    #[error("T3 Code sent an answer this adapter does not understand")]
    Unexpected,
}

pub trait Subscription: Send {
    fn next(&mut self) -> impl Future<Output = Result<FeedItem, T3Error>> + Send;
}

pub trait EventFeed: Send + Sync + 'static {
    type Subscription: Subscription;

    fn subscribe(
        &self,
        topic: Topic,
        cursor: Option<String>,
    ) -> impl Future<Output = Result<Self::Subscription, T3Error>> + Send;
}

pub trait ThreadReader: Send + Sync + 'static {
    fn waiting(&self) -> impl Future<Output = Result<Vec<ThreadId>, T3Error>> + Send;

    fn state(&self, thread: &ThreadId)
    -> impl Future<Output = Result<ThreadState, T3Error>> + Send;
}

pub trait RunReader: Send + Sync + 'static {
    fn started_at_ms(
        &self,
        thread: &ThreadId,
        run: &RunId,
    ) -> impl Future<Output = Result<Option<i64>, T3Error>> + Send;
}

pub trait ThreadRunner: ThreadReader {
    fn launch(&self, launch: &Launch) -> impl Future<Output = Result<ThreadId, T3Error>> + Send;

    fn find(&self, request: &str)
    -> impl Future<Output = Result<Option<ThreadId>, T3Error>> + Send;

    fn scope(&self, thread: &ThreadId) -> impl Future<Output = Result<Scope, T3Error>> + Send;

    fn answer(
        &self,
        thread: &ThreadId,
    ) -> impl Future<Output = Result<Option<Answer>, T3Error>> + Send;

    fn stop(&self, thread: &ThreadId) -> impl Future<Output = Result<(), T3Error>> + Send;

    fn send(
        &self,
        thread: &ThreadId,
        text: &Prompt,
        request: &str,
    ) -> impl Future<Output = Result<(), T3Error>> + Send;

    fn session(&self) -> Option<i64>;
}
