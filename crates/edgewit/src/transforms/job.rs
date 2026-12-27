//! The job that runs each transform when it is due, on a single node or on the cluster manager.

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::Router;
use edgewit_core::search::now;
use edgewit_transform::definition::Definition;
use tokio::sync::Semaphore;

use super::{
    run::Run,
    store::{self, Entry, Stored},
};
use crate::{forward::run::Source, indices::blocking};

/// How often the job looks for transforms that are due. Schedules have seconds as their smallest unit.
const EVERY: Duration = Duration::from_secs(1);

/// How many transforms run at once, so that they leave a small machine time for its other work.
const AT_ONCE: usize = 2;

/// Starts the job, which works through `api`: that of the whole cluster, without sign-in.
pub fn start(source: Source, api: Router) {
    let api = Arc::new(api);
    let _ = source.node.transforms.api.set(Arc::downgrade(&api));
    tokio::spawn(job(source, api));
}

/// When a transform is due, as long as nobody changes it.
struct Due {
    seq_no: u64,
    transform: Definition,
    at: Option<i64>,
}

async fn job(source: Source, api: Arc<Router>) {
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let slots = Arc::new(Semaphore::new(AT_ONCE));
    let mut due: HashMap<String, Due> = HashMap::new();
    loop {
        every.tick().await;
        if !source.active() {
            due.clear();
            continue;
        }
        // Its writes would be refused (ADR 0133).
        if source.node.settings.guards().blocked() {
            continue;
        }
        let data = source.node.data_dir.clone();
        let Ok(stored) = blocking(move || Ok(store::load(&data)?)).await else {
            tracing::warn!("transforms: cannot read {}", store::FILE);
            continue;
        };
        for (id, entry, transform) in to_run(&mut due, stored, now()) {
            // The run before takes longer than its period: this one is left out.
            let Some(running) = source.node.transforms.run(&id) else {
                continue;
            };
            let (source, api, slots) = (source.clone(), Arc::clone(&api), Arc::clone(&slots));
            tokio::spawn(async move {
                let _running = running;
                let Ok(_slot) = slots.acquire().await else {
                    return;
                };
                let run = Run::new(&source, &api, id.clone(), (entry, transform));
                if let Err(reason) = Box::pin(run.go()).await {
                    tracing::warn!("the state of the transform [{id}] is not stored: {reason}");
                }
            });
        }
    }
}

/// The transforms of `stored` whose time has come at `now`. `due` keeps when each is next.
fn to_run(
    due: &mut HashMap<String, Due>,
    stored: Stored,
    now: i64,
) -> Vec<(String, Entry, Definition)> {
    due.retain(|id, _| stored.transforms.contains_key(id));
    let mut found = Vec::new();
    for (id, entry) in stored.transforms {
        if due.get(&id).is_none_or(|due| due.seq_no != entry.seq_no) {
            let transform = match entry.definition() {
                Ok(transform) => transform,
                Err(refusal) => {
                    tracing::warn!("cannot use the transform [{id}]: {}", refusal.reason);
                    continue;
                }
            };
            let new = Due {
                seq_no: entry.seq_no,
                at: transform
                    .enabled
                    .then(|| transform.schedule.next(now))
                    .flatten(),
                transform,
            };
            due.insert(id.clone(), new);
        }
        if let Some(due) = due.get_mut(&id)
            && due.at.is_some_and(|at| at <= now)
        {
            due.at = due.transform.schedule.next(now);
            found.push((id, entry, due.transform.clone()));
        }
    }
    found
}

#[cfg(test)]
mod tests;
