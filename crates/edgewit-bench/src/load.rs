//! `compare`'s load mode: several clients send the whole search workload at once, round-robin, for a fixed time,
//! so the report shows throughput and tail latency rather than one client's best case.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::task::JoinSet;

use crate::report::Load;

/// What each client sends: the `_search` URL of a node (client `n` takes node `n`) and the request bodies it cycles
/// through.
pub struct Workload {
    pub urls: Vec<String>,
    pub bodies: Vec<String>,
}

/// Runs `clients` concurrent clients over `workload` for `duration`. Client `n` starts at body `n`, so the clients
/// spread over the searches from the first request.
pub async fn run(
    client: &reqwest::Client,
    workload: Arc<Workload>,
    clients: usize,
    duration: Duration,
) -> Load {
    let deadline = Instant::now() + duration;
    let started = Instant::now();
    let mut tasks = JoinSet::new();
    for offset in 0..clients {
        let (client, workload) = (client.clone(), Arc::clone(&workload));
        tasks.spawn(async move { one_client(&client, &workload, offset, deadline).await });
    }
    let mut load = Load {
        clients,
        ..Load::default()
    };
    while let Some(done) = tasks.join_next().await {
        if let Ok((latencies, errors)) = done {
            load.latencies.extend(latencies);
            load.errors += errors;
        } else {
            load.errors += 1;
        }
    }
    load.elapsed = started.elapsed();
    load.latencies.sort();
    load
}

/// One client's latencies and failed requests until `deadline`.
async fn one_client(
    client: &reqwest::Client,
    workload: &Workload,
    offset: usize,
    deadline: Instant,
) -> (Vec<Duration>, u64) {
    let (mut latencies, mut errors) = (Vec::new(), 0);
    let Some(url) = workload.urls.get(offset % workload.urls.len().max(1)) else {
        return (latencies, errors);
    };
    let count = workload.bodies.len().max(1);
    let mut next = offset;
    while Instant::now() < deadline {
        let Some(body) = workload.bodies.get(next % count) else {
            break;
        };
        next += 1;
        let started = Instant::now();
        let ok = match client
            .post(url)
            .header("content-type", "application/json")
            .body(body.clone())
            .send()
            .await
        {
            Ok(response) => response.status().is_success() && response.bytes().await.is_ok(),
            Err(_) => false,
        };
        if ok {
            latencies.push(started.elapsed());
        } else {
            errors += 1;
        }
    }
    (latencies, errors)
}
