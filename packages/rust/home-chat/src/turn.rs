use std::future::Future;
use std::pin::Pin;

use serde_json::Value;
use tokio::sync::mpsc;

use super::model::ErrorKey;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEvent {
    Delta(String),
    Tool { name: String, done: bool },
    Completed(String),
    Failed(ErrorKey),
}

pub struct Turn<'a> {
    pub session: &'a str,
    pub title: Option<&'a str>,
    pub message: Value,
}

pub trait TurnApi: Send + Sync {
    fn run<'a>(&'a self, turn: Turn<'a>, sink: mpsc::Sender<TurnEvent>) -> BoxFuture<'a, ()>;

    fn title<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Option<String>>;

    fn patch<'a>(&'a self, session: &'a str, fields: Value) -> BoxFuture<'a, Result<(), ErrorKey>>;

    fn delete<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Result<(), ErrorKey>>;

    fn cancel<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        let _ = session;
        Box::pin(async {})
    }
}
