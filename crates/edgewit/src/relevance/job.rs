//! The job that runs experiments when their schedules say so, on a single node or on the cluster manager.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};

use edgewit_core::{id, search::now};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::{
    run::Run,
    schedules::{self, Schedule, Schedules},
    settings,
    store::{Access, Kind, timestamp},
};
use crate::{detectors::held, forward::run::Source, indices::blocking, internal::Failed};

/// How often the job looks for experiments whose time has come. Cron expressions have minutes as their smallest unit.
const EVERY: Duration = Duration::from_secs(1);

/// How many experiments the job runs at once, so that they leave a small machine time for its other work. The others
/// wait.
const AT_ONCE: usize = 1;

/// Starts the job.
pub fn start(source: Source) {
    tokio::spawn(job(source));
}

async fn job(source: Source) {
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let slots = Arc::new(Semaphore::new(AT_ONCE));
    // The next run of each schedule.
    let mut next = HashMap::new();
    let running = Arc::new(Mutex::new(HashSet::new()));
    loop {
        every.tick().await;
        let settings = &source.node.settings;
        let is_on = settings.is_on(settings::ENABLED) && settings.is_on(settings::SCHEDULES);
        if !source.active() || !is_on {
            next.clear();
            continue;
        }
        // Its writes would be refused (ADR 0133).
        if settings.guards().blocked() {
            continue;
        }
        let data = source.node.data_dir.clone();
        let Ok(all) = blocking(move || Ok(schedules::load(&data)?)).await else {
            tracing::warn!("scheduled experiments: cannot read {}", schedules::FILE);
            continue;
        };
        for (id, schedule) in due(&mut next, &all, now()) {
            if !held(&running).insert(id.clone()) {
                tracing::warn!("the experiment [{id}] still runs: this run is left out");
                continue;
            }
            let (source, slots, running) =
                (source.clone(), Arc::clone(&slots), Arc::clone(&running));
            tokio::spawn(async move {
                let _slot = slots.acquire_owned().await;
                if let Err(failed) = run(&source, &id, schedule).await {
                    tracing::warn!("the scheduled experiment [{id}] failed: {}", failed.reason);
                }
                held(&running).remove(&id);
            });
        }
    }
}

/// The schedules whose time has come at `now`. `next` keeps when each comes next; one that is new begins now.
fn due(
    next: &mut HashMap<String, (Schedule, Option<i64>)>,
    all: &Schedules,
    now: i64,
) -> Vec<(String, Schedule)> {
    next.retain(|id, (schedule, _)| all.get(id) == Some(schedule));
    let mut due = Vec::new();
    for (id, schedule) in all {
        let (_, at) = next
            .entry(id.clone())
            .or_insert_with(|| (schedule.clone(), schedule.next(now).ok().flatten()));
        if at.is_some_and(|at| at <= now) {
            *at = schedule.next(now).ok().flatten();
            due.push((id.clone(), schedule.clone()));
        }
    }
    due
}

/// Runs the experiment `id` with the permissions of the user of its schedule, and keeps what comes of it.
async fn run(source: &Source, id: &str, schedule: Schedule) -> Result<(), Failed> {
    let access = Access::of(&source.engine, &source.node, schedule.user)?;
    let Some(experiment) = access.get(Kind::Experiments, id).await? else {
        return access.unschedule(id).await;
    };
    let new = id::uuid().map_err(|err| Failed::without_answer(err.to_string()))?;
    let mut kept = json!({
        "id": new, "experimentId": id, "timestamp": timestamp(), "status": "PROCESSING", "results": null,
    });
    access.put(Kind::Runs, &kept).await?;
    let last = json!({"lastUpdateTime": now()});
    access.change(Kind::Jobs, id, &last).await?;
    let longest = settings::millis(&source.node, settings::SCHEDULE_TIMEOUT);
    let longest = Duration::from_millis(u64::try_from(longest).unwrap_or_default());
    let results = tokio::time::timeout(longest, results(&access, &experiment, &new)).await;
    (kept["status"], kept["results"]) = match results {
        Ok(Ok(results)) => (json!("COMPLETED"), Value::Array(results)),
        Ok(Err(why)) => (json!("ERROR"), json!([{"error": why}])),
        Err(_) => (json!("TIMEOUT"), Value::Null),
    };
    access.refresh().await?;
    let part =
        json!({"status": kept["status"], "results": kept["results"], "timestamp": timestamp()});
    access.change(Kind::Runs, &new, &part).await
}

async fn results(access: &Access, experiment: &Value, run: &str) -> Result<Vec<Value>, String> {
    let run = Run::again(access.clone(), experiment, run.to_owned()).await?;
    access.node.relevance.ran(run.kind);
    run.results().await
}

#[cfg(test)]
mod tests;
