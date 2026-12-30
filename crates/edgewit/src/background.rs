//! What the server runs beside the API: recovery after the start, and the schedulers.

use std::{sync::Arc, time::Duration};

use edgewit::{ism::history::Tidier, search::rolled_up};
use edgewit_core::{engine::Engine, ism::rules};

/// Starts recovery and the schedulers. In a cluster the manager runs rollups and ISM
/// ([`edgewit::cluster::jobs`]).
pub fn spawn(
    engine: &Arc<Engine>,
    node: &Arc<edgewit::node::Node>,
    config: &edgewit::config::Config,
    cluster: Option<Arc<edgewit::cluster::Cluster>>,
) {
    let clustered = cluster.is_some();
    tokio::spawn(recover(Arc::clone(engine)));
    tokio::spawn(edgewit::workload::busy::watch(node.data_dir.clone()));
    let disk_checks = edgewit::disk_health::run(Arc::clone(node), cluster.clone());
    tokio::spawn(disk_checks);
    tokio::spawn(edgewit::snapshot_takers::end_own(Arc::clone(engine)));
    tokio::spawn(refresh_scheduler(Arc::clone(engine)));
    let insights = edgewit::insights::history::run(Arc::clone(node), cluster.clone());
    tokio::spawn(insights);
    tokio::spawn(edgewit::remote_store::scheduler(
        Arc::clone(engine),
        cluster,
    ));
    tokio::spawn(edgewit::async_search::sweeper(Arc::clone(node)));
    tokio::spawn(edgewit::ml::local::cleaner(Arc::clone(node)));
    if !clustered {
        tokio::spawn(edgewit::ingestion::readers::run(
            Arc::clone(engine),
            Arc::clone(node),
            None,
        ));
        tokio::spawn(rollup_scheduler(Arc::clone(engine), Arc::clone(node)));
    }
    tokio::spawn(retention_scheduler(
        Arc::clone(engine),
        Arc::clone(node),
        Duration::from_secs(config.retention.check_interval_secs),
    ));
}

/// Replays every index's WAL (spec §3 D3). A server that cannot recover its data stops.
async fn recover(engine: Arc<Engine>) {
    let result = tokio::task::spawn_blocking(move || engine.recover()).await;
    match result {
        Ok(Ok(())) => tracing::info!("recovery done"),
        Ok(Err(err)) => {
            eprintln!("edgewit: recovery failed: {err}");
            std::process::exit(1);
        }
        Err(failed) => edgewit::shutdown::resume(failed).await,
    }
}

/// Refreshes indices as their `refresh_interval` passes (spec §3 D6).
async fn refresh_scheduler(engine: Arc<Engine>) {
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let engine = Arc::clone(&engine);
        if let Err(failed) = tokio::task::spawn_blocking(move || engine.refresh_due()).await {
            edgewit::shutdown::resume(failed).await;
        }
    }
}

/// Deletes expired documents of indices with `index.data.retention` every `every` (ADR 0012), but not from a
/// read-only node (ADR 0133).
async fn retention_scheduler(engine: Arc<Engine>, node: Arc<edgewit::node::Node>, every: Duration) {
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if node.settings.guards().read_only {
            continue;
        }
        let engine = Arc::clone(&engine);
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            });
        match tokio::task::spawn_blocking(move || engine.expire(now_ms)).await {
            Ok(expired) => {
                for (index, count) in expired {
                    tracing::info!("index [{index}]: {count} documents expired");
                }
            }
            Err(failed) => edgewit::shutdown::resume(failed).await,
        }
    }
}

/// How soon a change of the interval counts.
const LOOKS: Duration = Duration::from_secs(5);

/// Steps the indices ISM policies manage every `every` (ADR 0016), or as often as the cluster setting says (ADR 0448),
/// while the node is not read-only.
pub async fn ism_scheduler(
    engine: Arc<Engine>,
    node: Arc<edgewit::node::Node>,
    api: axum::Router,
    every: Duration,
) {
    let merges = Arc::default();
    let mut history = Tidier::default();
    let mut last = tokio::time::Instant::now();
    loop {
        if !node.settings.guards().blocked() {
            let now = edgewit_core::search::now();
            history.tidy(&api, &engine, now).await;
        }
        // The setting may change while this waits.
        let rest = edgewit::sm_jobs::ism_pause(&node, every).saturating_sub(last.elapsed());
        if !rest.is_zero() {
            tokio::time::sleep(rest.min(LOOKS)).await;
            continue;
        }
        last = tokio::time::Instant::now();
        if node.settings.guards().blocked() || !node.settings.is_on(rules::ENABLED) {
            continue;
        }
        let (engine, api, merges) = (Arc::clone(&engine), api.clone(), Arc::clone(&merges));
        let node = Arc::clone(&node);
        let now_ms = edgewit_core::search::now();
        match tokio::task::spawn_blocking(move || {
            let disk = || {
                let disk = edgewit::sm_jobs::local_storage(&engine, &node.data_dir);
                Ok(vec![disk])
            };
            edgewit::sm_jobs::ism_tick(&engine, &node, &api, &merges, &disk, now_ms)
        })
        .await
        {
            Ok(failures) => {
                for failure in failures {
                    tracing::warn!("ISM: {failure}");
                }
            }
            Err(failed) => edgewit::shutdown::resume(failed).await,
        }
    }
}

/// Runs rollup jobs as their schedules come due (ADR 0013), checking every second
/// while the node is not read-only.
async fn rollup_scheduler(engine: Arc<Engine>, node: Arc<edgewit::node::Node>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if node.settings.guards().blocked() || !node.settings.is_on(rolled_up::JOBS) {
            continue;
        }
        let engine = Arc::clone(&engine);
        let now_ms = edgewit_core::search::now();
        if let Err(failed) = tokio::task::spawn_blocking(move || engine.run_rollups(now_ms)).await {
            edgewit::shutdown::resume(failed).await;
        }
    }
}
