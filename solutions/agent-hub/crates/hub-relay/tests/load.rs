mod support;

use std::sync::Arc;
use std::time::Duration;

use hub_relay::relay::RelayLimits;
use support::{echo, start};
use tokio::task::JoinSet;

const NODES: u8 = 20;
const STREAMS_PER_NODE: usize = 10;
const ROUNDS: usize = 20;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn twenty_nodes_carry_two_hundred_streams() {
    let relay = Arc::new(start(RelayLimits::default()).await);
    let mut joining = JoinSet::new();
    for seed in 1..=NODES {
        let relay = relay.clone();
        joining.spawn(async move { relay.echo_node(seed).await });
    }
    let tunnels = joining.join_all().await;
    assert_eq!(relay.relay.router().online(), usize::from(NODES));

    let mut opening = JoinSet::new();
    for seed in 1..=NODES {
        for _ in 0..STREAMS_PER_NODE {
            let relay = relay.clone();
            opening.spawn(async move { relay.connect(seed).await });
        }
    }
    let channels = opening.join_all().await;
    let expected = usize::from(NODES) * STREAMS_PER_NODE;
    assert_eq!(relay.relay.router().active_streams(), expected);

    let mut talking = JoinSet::new();
    for mut channel in channels {
        talking.spawn(async move {
            let mut times = Vec::with_capacity(ROUNDS);
            for _ in 0..ROUNDS {
                times.push(echo(&mut channel, &[7; 1024]).await.expect("echo"));
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            times
        });
    }
    let mut times: Vec<Duration> = talking.join_all().await.into_iter().flatten().collect();
    times.sort_unstable();
    let percentile = |share: usize| times[times.len() * share / 100];
    println!("p50 {:?}, p99 {:?}", percentile(50), percentile(99));
    assert_eq!(times.len(), expected * ROUNDS);
    assert!(percentile(99) < Duration::from_secs(1));
    drop(tunnels);
}
