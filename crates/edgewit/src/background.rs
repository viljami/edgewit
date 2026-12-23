//! What a node runs besides answering requests: recovery after the start, and the schedulers of refreshes, retention,
//! ISM, rollups, snapshot policies, forwarding rules and monitors.

use std::{sync::Arc, time::Duration};

use edgewit_core::engine::Engine;

/// Starts recovery and the schedulers. In a cluster the manager runs rollups and ISM
/// ([`crate::cluster::jobs`]).
pub fn spawn(
    engine: &Arc<Engine>,
    node: &Arc<crate::node::Node>,
    config: &crate::config::Config,
    cluster: Option<Arc<crate::cluster::Cluster>>,
) {
    let clustered = cluster.is_some();
    tokio::spawn(recover(Arc::clone(engine)));
    tokio::spawn(crate::snapshot_takers::end_own(Arc::clone(engine)));
    tokio::spawn(refresh_scheduler(Arc::clone(engine)));
    tokio::spawn(crate::remote_store::scheduler(Arc::clone(engine), cluster));
    if !clustered {
        tokio::spawn(rollup_scheduler(Arc::clone(engine), Arc::clone(node)));
    }
    tokio::spawn(retention_scheduler(
        Arc::clone(engine),
        Arc::clone(node),
        Duration::from_secs(config.retention.check_interval_secs),
    ));
}

/// The API of a single node, which also runs its ISM and snapshot management policies through it (ADR 0072), its
/// forwarding rules (ADR 0129) and its monitors (ADR 0195).
pub fn single_node_api(
    engine: &Arc<Engine>,
    node: Arc<crate::node::Node>,
    config: &crate::config::Config,
) -> axum::Router {
    let ism_every = Duration::from_secs(config.ism.job_interval_secs);
    let source = crate::forward::run::Source {
        engine: Arc::clone(engine),
        node: Arc::clone(&node),
        cluster: None,
    };
    tokio::spawn(crate::forward::run::run(source.clone()));
    let api = crate::app_with(Arc::clone(engine), Arc::clone(&node));
    tokio::spawn(crate::sm_jobs::scheduler(Arc::clone(engine), api.clone()));
    crate::alerting::run::start(source, api.clone());
    tokio::spawn(ism_scheduler(
        Arc::clone(engine),
        node,
        api.clone(),
        ism_every,
    ));
    api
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
        Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
    }
}

/// Refreshes indices as their `refresh_interval` passes (spec §3 D6).
async fn refresh_scheduler(engine: Arc<Engine>) {
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let engine = Arc::clone(&engine);
        if let Err(panicked) = tokio::task::spawn_blocking(move || engine.refresh_due()).await {
            std::panic::resume_unwind(panicked.into_panic());
        }
    }
}

/// Deletes expired documents of indices with `index.data.retention` every `every` (ADR 0012), but not from a
/// read-only node (ADR 0133).
async fn retention_scheduler(engine: Arc<Engine>, node: Arc<crate::node::Node>, every: Duration) {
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
            Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
        }
    }
}

/// Steps the indices ISM policies manage every `every` (ADR 0016), while the node is not read-only.
async fn ism_scheduler(
    engine: Arc<Engine>,
    node: Arc<crate::node::Node>,
    api: axum::Router,
    every: Duration,
) {
    let merges = Arc::default();
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if node.settings.guards().blocked() {
            continue;
        }
        let (engine, api, merges) = (Arc::clone(&engine), api.clone(), Arc::clone(&merges));
        let node = Arc::clone(&node);
        let now_ms = edgewit_core::search::now();
        match tokio::task::spawn_blocking(move || {
            let disk = || {
                let disk = crate::sm_jobs::local_storage(&engine, &node.data_dir);
                Ok(vec![disk])
            };
            crate::sm_jobs::ism_tick(&engine, &api, &merges, &disk, now_ms)
        })
        .await
        {
            Ok(failures) => {
                for failure in failures {
                    tracing::warn!("ISM: {failure}");
                }
            }
            Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
        }
    }
}

/// Runs rollup jobs as their schedules come due (ADR 0013), checking every second
/// while the node is not read-only.
async fn rollup_scheduler(engine: Arc<Engine>, node: Arc<crate::node::Node>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if node.settings.guards().blocked() {
            continue;
        }
        let engine = Arc::clone(&engine);
        let now_ms = edgewit_core::search::now();
        if let Err(panicked) = tokio::task::spawn_blocking(move || engine.run_rollups(now_ms)).await
        {
            std::panic::resume_unwind(panicked.into_panic());
        }
    }
}
