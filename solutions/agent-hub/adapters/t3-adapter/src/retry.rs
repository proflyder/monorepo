use std::time::Duration;

use backon::{BackoffBuilder as _, ExponentialBackoff, ExponentialBuilder};

#[derive(Debug)]
pub struct Retry {
    first: Duration,
    longest: Duration,
    delays: ExponentialBackoff,
}

impl Retry {
    pub fn new(first: Duration, longest: Duration) -> Self {
        Self {
            first,
            longest,
            delays: delays(first, longest),
        }
    }

    pub fn reset(&mut self) {
        self.delays = delays(self.first, self.longest);
    }

    pub async fn wait(&mut self) {
        let delay = self.delays.next().unwrap_or(self.longest);
        tokio::time::sleep(delay).await;
    }
}

fn delays(first: Duration, longest: Duration) -> ExponentialBackoff {
    ExponentialBuilder::default()
        .with_min_delay(first)
        .with_max_delay(longest)
        .without_max_times()
        .with_jitter()
        .build()
}
