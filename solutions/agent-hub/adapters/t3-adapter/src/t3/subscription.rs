use std::collections::VecDeque;
use std::time::Duration;

use reqwest::Response;

use super::reply::feed_item;
use super::{FeedItem, SseParser, Subscription, T3Error, Topic};

#[derive(Debug)]
pub struct McpSubscription {
    response: Response,
    topic: Topic,
    parser: SseParser,
    messages: VecDeque<Vec<u8>>,
    silence: Duration,
}

impl McpSubscription {
    pub(super) const fn new(
        response: Response,
        topic: Topic,
        parser: SseParser,
        silence: Duration,
    ) -> Self {
        Self {
            response,
            topic,
            parser,
            messages: VecDeque::new(),
            silence,
        }
    }
}

impl Subscription for McpSubscription {
    async fn next(&mut self) -> Result<FeedItem, T3Error> {
        loop {
            while let Some(message) = self.messages.pop_front() {
                if let Some(item) = feed_item(self.topic, &message)? {
                    return Ok(item);
                }
            }
            let chunk = tokio::time::timeout(self.silence, self.response.chunk())
                .await
                .map_err(|_| T3Error::Interrupted)?
                .map_err(|_| T3Error::Interrupted)?
                .ok_or(T3Error::Interrupted)?;
            self.messages
                .extend(self.parser.push(&chunk).map_err(|_| T3Error::Unexpected)?);
        }
    }
}
