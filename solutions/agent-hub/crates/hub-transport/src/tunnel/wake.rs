use std::time::Duration;

use hub_protocol::port::Clock;
use tokio::time::sleep;

const CHECK: Duration = Duration::from_secs(1);
const JUMP: Duration = Duration::from_secs(5);

pub(super) async fn after_sleep(clock: &impl Clock) {
    loop {
        let before = clock.boot_time();
        sleep(CHECK).await;
        if clock.boot_time().saturating_since(before) >= CHECK + JUMP {
            return;
        }
    }
}
