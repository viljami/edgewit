//! The job that has each detector look when it is time, on a single node or on the cluster manager.

use std::{
    collections::HashMap,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use axum::Router;
use edgewit_core::search::now;
use edgewit_detector::{
    definition::{Definition, FEWEST_ROWS, Purpose},
    result::NO_DATA,
    task::State,
};
use tokio::sync::Semaphore;

use super::{
    Detectors,
    access::Access,
    held,
    live::{Look, Progress},
    past::Past,
    store::{self, Entry, Stored},
    trial::Trial,
};
use crate::{forward::run::Source, indices::blocking, internal::Failed};

/// How often the job looks for detectors whose time has come. Intervals have seconds as their smallest unit.
const EVERY: Duration = Duration::from_secs(1);

/// How many detectors look at once, so that they leave a small machine time for its other work, and how many of them at
/// old documents.
const AT_ONCE: usize = 2;
const PAST_AT_ONCE: usize = 1;

/// Starts the jobs of the detectors and of the forecasters, which work through `api`: that of the whole cluster, without sign-in.
pub fn start(source: Source, api: Router) {
    let api = Arc::new(api);
    source.node.api.set(&api, Arc::clone(&source.engine));
    tokio::spawn(job(source.clone(), Arc::clone(&api), Purpose::Detect));
    tokio::spawn(job(source, api, Purpose::Forecast));
}

/// Runs as long as the node does, and so keeps the API for as long.
async fn job(source: Source, _api: Arc<Router>, purpose: Purpose) {
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let live = Arc::new(Semaphore::new(AT_ONCE));
    let past = Arc::new(Semaphore::new(PAST_AT_ONCE));
    // The end of the last interval that each detector looked at.
    let mut done: HashMap<String, i64> = HashMap::new();
    loop {
        every.tick().await;
        if !source.active() {
            // Another node goes on from what the index has.
            Detectors::of(&source.node, purpose).forget_all();
            done.clear();
            continue;
        }
        // Its writes would be refused (ADR 0133).
        if source.node.settings.guards().blocked() {
            continue;
        }
        let data = source.node.data_dir.clone();
        let Ok(stored) = blocking(move || Ok(store::load(&data, purpose)?)).await else {
            tracing::warn!(
                "the {}s: cannot read {}",
                purpose.noun(),
                store::file(purpose)
            );
            continue;
        };
        for (id, entry) in &stored.detectors {
            if entry.looks_back() {
                look_back(&source, (id, entry), &past);
            }
        }
        for (id, entry, end) in due(&mut done, &stored, now()) {
            look(&source, (id, entry), end, &live);
        }
        end_others(&source, &stored, purpose);
    }
}

/// The detectors of `stored` whose time has come at `now`, with the end of the interval to look at. `done` keeps the
/// last ones.
fn due(done: &mut HashMap<String, i64>, stored: &Stored, now: i64) -> Vec<(String, Entry, i64)> {
    done.retain(|id, _| {
        stored
            .detectors
            .get(id)
            .is_some_and(|entry| entry.on_since().is_some())
    });
    let mut found = Vec::new();
    for (id, entry) in &stored.detectors {
        let Some(since) = entry.on_since() else {
            continue;
        };
        let detector = match entry.definition() {
            Ok(detector) => detector,
            Err(refusal) => {
                tracing::warn!("cannot use [{id}]: {}", refusal.reason);
                continue;
            }
        };
        let end = last_end(&detector, since, now);
        if done.get(id) != Some(&end) {
            done.insert(id.clone(), end);
            found.push((id.clone(), entry.clone(), end));
        }
    }
    found
}

/// The end of the last interval that a detector looks at that was turned on at `since`.
fn last_end(detector: &Definition, since: i64, now: i64) -> i64 {
    let every = detector.every();
    since + (now - since).div_euclid(every) * every - detector.delay.millis()
}

/// Has a detector look at the interval before `end`, unless it still looks at the one before.
fn look(source: &Source, (id, entry): (String, Entry), end: i64, slots: &Arc<Semaphore>) {
    let Some(running) = Detectors::of(&source.node, entry.purpose()).run(&id) else {
        return;
    };
    let (source, slots) = (source.clone(), Arc::clone(slots));
    tokio::spawn(async move {
        let _running = running;
        let Ok(_slot) = slots.acquire().await else {
            return;
        };
        let counts = &Detectors::of(&source.node, entry.purpose()).counts;
        let looked = look_now(&source, (&id, &entry), Some(end)).await;
        counts.looked(entry.is_parted(), looked.is_err());
        let progress = looked.unwrap_or_else(|failed| {
            tracing::warn!(
                "the {} [{id}] failed: {}",
                entry.purpose().noun(),
                failed.reason
            );
            Progress {
                needs: FEWEST_ROWS as u64,
                error: Some(failed.reason),
            }
        });
        if let Err(reason) = note(&source, &entry, progress).await {
            tracing::warn!("the state of [{id}] is not stored: {reason}");
        }
    });
}

/// Looks at the interval before `end`; without one, the detector stops, and what it knows is kept.
async fn look_now(
    source: &Source,
    (id, entry): (&str, &Entry),
    end: Option<i64>,
) -> Result<Progress, Failed> {
    let detector = entry
        .definition()
        .map_err(|refusal| Failed::without_answer(refusal.reason))?;
    let of = (&source.engine, &source.node);
    let access = Access::to(entry.purpose(), of, entry.user.clone())?;
    let look = Look {
        access: &access,
        id,
        detector: &detector,
        since: entry.since,
        version: entry.version,
    };
    let watch = access.detectors().watch(id);
    let mut watch = watch.lock().await;
    if let Some(end) = end {
        return look.go(&mut watch, end).await;
    }
    look.end(&mut watch).await.map(|()| Progress {
        needs: 0,
        error: None,
    })
}

/// Stores how far a detector is, when that is news.
async fn note(source: &Source, entry: &Entry, progress: Progress) -> Result<(), String> {
    let Some(task) = &entry.live else {
        return Ok(());
    };
    let needed = u32::try_from(progress.needs).unwrap_or_default();
    let init = 1.0 - f64::from(needed) / f64::from(u32::try_from(FEWEST_ROWS).unwrap_or(1));
    let state = match (entry.purpose(), &progress.error) {
        (Purpose::Forecast, Some(error)) if error.starts_with(NO_DATA) => {
            State::AwaitingDataToRestart
        }
        (Purpose::Forecast, Some(_)) => State::ForecastFailure,
        (_, _) if needed == 0 => State::Running,
        (Purpose::Forecast, None) => State::AwaitingDataToInit,
        (Purpose::Detect, _) => State::Init,
    };
    if (task.state, task.init.to_bits(), &task.error) == (state, init.to_bits(), &progress.error) {
        return Ok(());
    }
    let of = (&source.engine, &source.node);
    let access = Access::to(entry.purpose(), of, None).map_err(|failed| failed.reason)?;
    let edit = move |task: &mut edgewit_detector::task::Task| {
        task.state = state;
        task.init = init;
        task.error.clone_from(&progress.error);
        task.updated = now();
    };
    store::record_from(&access, task.id.clone(), edit)
        .await
        .map(|_| ())
}

/// Has a detector look at old documents, or a forecaster try itself on them, unless it does so already.
fn look_back(source: &Source, (id, entry): (&str, &Entry), slots: &Arc<Semaphore>) {
    let Some(task) = entry.past.clone() else {
        return;
    };
    let purpose = entry.purpose();
    let Some(running) = Detectors::of(&source.node, purpose).run(&task.id) else {
        return;
    };
    let (source, slots, id) = (source.clone(), Arc::clone(slots), id.to_owned());
    let user = entry.user.clone();
    tokio::spawn(async move {
        let _running = running;
        let Ok(_slot) = slots.acquire().await else {
            return;
        };
        let counts = &Detectors::of(&source.node, purpose).counts;
        counts.past.fetch_add(1, Ordering::Relaxed);
        let went = async {
            let of = (&source.engine, &source.node);
            let access = Access::to(purpose, of, user).map_err(|failed| failed.reason)?;
            let detector = Definition::of(purpose, &task.detector);
            let detector = detector.map_err(|refusal| refusal.reason)?;
            if purpose == Purpose::Forecast {
                let trial = Trial {
                    access: &access,
                    id: &id,
                    task: &task,
                    forecaster: detector,
                };
                let went = trial.go().await;
                counts.looked(trial.forecaster.is_parted(), went != Ok(true));
                return went.map(|_| ());
            }
            let past = Past {
                access: &access,
                id: &id,
                task: &task,
                detector,
            };
            past.go().await
        };
        if let Err(reason) = Box::pin(went).await {
            tracing::warn!("the look of [{id}] at old documents failed: {reason}");
        }
    });
}

/// Ends the watches of detectors that are off or gone.
fn end_others(source: &Source, stored: &Stored, purpose: Purpose) {
    let detectors = Detectors::of(&source.node, purpose);
    let watched: Vec<String> = held(&detectors.watches).keys().cloned().collect();
    for id in watched {
        let entry = stored.detectors.get(&id);
        if entry.is_some_and(|entry| entry.on_since().is_some()) {
            continue;
        }
        let Some(running) = detectors.run(&id) else {
            continue;
        };
        let (source, entry) = (source.clone(), entry.cloned());
        tokio::spawn(async move {
            let _running = running;
            if let Some(entry) = entry
                && let Err(failed) = look_now(&source, (&id, &entry), None).await
            {
                tracing::warn!("the models of [{id}] are not kept: {}", failed.reason);
            }
            Detectors::of(&source.node, purpose).forget(&id);
        });
    }
}

#[cfg(test)]
mod tests;
