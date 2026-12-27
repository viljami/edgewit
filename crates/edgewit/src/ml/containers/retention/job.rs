//! The job that removes what has run out from all containers, on a single node or on the cluster manager. When it ran last is in
//! `.plugins-ml-jobs`, as OpenSearch keeps its schedule, so a node that restarts, or another one, goes on from there.

use std::{sync::Arc, time::Duration};

use axum::http::Method;
use edgewit_agent_memory::{report::From, report::Report};
use serde_json::{Value, json};
use tokio::sync::OwnedMutexGuard;

use super::{
    super::{Containers, now},
    page,
    sweep::{Limits, Sweep, noted},
};
use crate::{forward::run::Source, internal::Failed, ml::settings, node::Node};

/// How often the job looks whether it is time.
const EVERY: Duration = Duration::from_secs(5);

const JOBS: &str = ".plugins-ml-jobs";
const NAME: &str = "MEMORY_RETENTION";

const HOUR: i64 = 60 * 60 * 1000;

/// Starts the job.
pub fn start(source: Source) {
    tokio::spawn(async move {
        let mut every = tokio::time::interval(EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Whether the time of the last run is forgotten: that of a job that is off says nothing about when to run next.
        let mut is_forgotten = false;
        loop {
            every.tick().await;
            let guards = source.node.settings.guards();
            if !source.active() || guards.blocked() {
                is_forgotten = false;
                continue;
            }
            let is_on = is_on(&source.node);
            if !is_on && is_forgotten {
                continue;
            }
            let Ok(containers) = Containers::of_node(&source.node) else {
                continue;
            };
            let looked = if is_on {
                look(&source, &containers).await
            } else {
                containers.forget_run().await
            };
            is_forgotten = !is_on && looked.is_ok();
            if let Err(failed) = looked {
                tracing::warn!(
                    "the memories that ran out are still there: {}",
                    failed.reason
                );
            }
        }
    });
}

fn is_on(node: &Node) -> bool {
    let is_on = |name| node.settings.is_on(name);
    is_on(settings::AGENT_MEMORY) && is_on(settings::RETENTION)
}

/// Runs if it is time. The first time only begins to count, so there is time for a dry run.
async fn look(source: &Source, containers: &Containers) -> Result<(), Failed> {
    let hours = Limits::of(&source.node.settings).hours;
    let last = containers.document(true, JOBS, NAME).await?;
    let last = last.and_then(|job| job["schedule"]["interval"]["start_time"].as_i64());
    let is_due = last.is_some_and(|last| last + hours * HOUR <= now());
    let begins = last.is_none();
    if begins {
        let mapping = json!({
            "settings": {"index.hidden": true, "number_of_shards": 1},
            "mappings": {"dynamic": false, "properties": {"name": {"type": "keyword"}}},
        });
        containers.prepare(true, JOBS, &mapping).await?;
    }
    if !begins && !is_due {
        return Ok(());
    }
    // Before the run: one that fails is not tried again right away.
    containers.note_run(hours).await?;
    let turn = Arc::clone(&source.node.ml.sweeping).try_lock_owned();
    if is_due && let Ok(turn) = turn {
        run(containers, turn).await?;
    }
    Ok(())
}

impl Containers {
    /// Notes that the job, which runs every so many `hours`, ran now, or was turned on.
    async fn note_run(&self, hours: i64) -> Result<(), Failed> {
        let now = now();
        let job = json!({
            "name": NAME, "type": NAME, "enabled": true, "enabled_time": now, "last_update_time": now,
            "schedule": {"interval": {"start_time": now, "period": hours, "unit": "Hours"}},
            "lock_duration_seconds": 120,
        });
        let path = format!("/{JOBS}/_doc/{NAME}?refresh=true");
        self.ask(true, (Method::PUT, &path), Some(&job))
            .await
            .map(drop)
    }

    /// Forgets when the job ran.
    async fn forget_run(&self) -> Result<(), Failed> {
        if self.document(true, JOBS, NAME).await?.is_none() {
            return Ok(());
        }
        let path = format!("/{JOBS}/_doc/{NAME}?refresh=true");
        self.ask(true, (Method::DELETE, &path), None)
            .await
            .map(drop)
    }
}

/// Removes what has run out from all containers, one after another. `_turn` is kept until the end.
pub(super) async fn run(containers: &Containers, _turn: OwnedMutexGuard<()>) -> Result<(), Failed> {
    let mut after = None;
    loop {
        let hits = page(containers, None, after.as_ref()).await?;
        let Some(last) = hits.last() else {
            return Ok(());
        };
        after = Some(last["sort"].clone());
        for hit in &hits {
            // The settings can change during a long run.
            let limits = Limits::of(&containers.node.settings);
            if !is_on(&containers.node) {
                return Ok(());
            }
            let id = &hit["_id"];
            match sweep(containers, hit, limits).await {
                Ok(Some(report)) if report.total() > 0 => {
                    tracing::info!("removed {} memories that ran out from {id}", report.total());
                    tokio::time::sleep(Duration::from_secs(limits.rest)).await;
                }
                Ok(_) => {}
                Err(failed) => tracing::warn!(
                    "the memories that ran out in the container {id} are still there: {}",
                    failed.reason
                ),
            }
        }
    }
}

/// Removes what has run out from the container `hit`.
async fn sweep(
    containers: &Containers,
    hit: &Value,
    limits: Limits,
) -> Result<Option<Report>, Failed> {
    let opened = super::opened(hit).map_err(|refusal| Failed::without_answer(refusal.reason))?;
    let Some(opened) = noted(containers, opened, hit, limits, now()).await? else {
        return Ok(None);
    };
    let mut sweep = Sweep::dry(containers, &opened, limits);
    sweep.dry = false;
    let report = sweep.go().await?;
    Ok(Some(report).filter(|report| report.from != From::Nobody || report.total() > 0))
}
