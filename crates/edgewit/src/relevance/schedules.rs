//! Experiments that run again and again: when each does, and who said so. That is in
//! `<data_dir>/_search_relevance/schedules.json`, which the cluster shares and only this process's user may read,
//! because an experiment searches with the permissions of that user. An index has the schedules for people to read, as
//! in OpenSearch.

use std::{collections::BTreeMap, io, path::Path, sync::Arc};

use axum::response::Response;
use edgewit_alerting::{Refusal, schedule};
use edgewit_core::{atomic_file, search::now};

use edgewit_security::user::User;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Answer, Ask, listed, missing, plain, settings,
    store::{Access, Kind, timestamp},
    wrong,
};
use crate::{
    cluster::route::changing_state, detectors::held, error::OpenSearchError, indices::blocking,
    node::Node, render, state::AppState,
};

/// The file, below `data_dir`.
pub const FILE: &str = "_search_relevance/schedules.json";

/// When an experiment runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Schedule {
    /// The cron expression, in UTC.
    pub cron: String,
    /// Who wrote it, when security is on.
    pub user: Option<User>,
}

impl Schedule {
    /// As a job shows it.
    fn shown(&self) -> Value {
        json!({"cron": {"expression": self.cron, "timezone": "UTC"}})
    }

    /// The first run after `after`, in milliseconds since 1970.
    ///
    /// # Errors
    ///
    /// The expression cannot be used.
    pub fn next(&self, after: i64) -> Result<Option<i64>, Refusal> {
        let schedule = schedule::Schedule::parse(Some(&self.shown()))?;
        Ok(schedule.next(after, after))
    }
}

/// The schedules by the ids of their experiments.
pub(super) type Schedules = BTreeMap<String, Schedule>;

/// The schedules on this node's disk; none without a file.
pub(super) fn load(data_dir: &Path) -> io::Result<Schedules> {
    match atomic_file::read(&data_dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::other(format!("{FILE} is damaged: {err}"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Schedules::new()),
        Err(err) => Err(err),
    }
}

/// Puts `schedule` in place of the one of the experiment `id`, or takes that away: the one before.
fn change(node: &Node, id: &str, schedule: Option<Schedule>) -> io::Result<Option<Schedule>> {
    let _file = held(&node.schedules);
    let mut schedules = load(&node.data_dir)?;
    let before = match schedule {
        Some(schedule) => schedules.insert(id.to_owned(), schedule),
        None => schedules.remove(id),
    };
    let (dir, file) = FILE.split_once('/').unwrap_or(("", FILE));
    let bytes = serde_json::to_vec(&schedules)?;
    crate::security::store::write_private(&node.data_dir.join(dir), file, &bytes)?;
    Ok(before)
}

/// [`change`] for a request, which publishes it to the cluster.
async fn edit(
    state: &AppState,
    id: &str,
    schedule: Option<Schedule>,
) -> Result<Option<Schedule>, OpenSearchError> {
    let (node, id) = (Arc::clone(&state.node), id.to_owned());
    let change = blocking(move || Ok(change(&node, &id, schedule)?));
    changing_state(state, super::PATH, change).await
}

fn check(ask: &Ask) -> Result<bool, Response> {
    if ask.state.node.settings.is_on(settings::SCHEDULES) {
        return ask.checked();
    }
    Err(plain(403, "Scheduled experiments is disabled"))
}

/// Handles `POST /_plugins/_search_relevance/experiments/schedule`: runs an experiment again whenever a cron expression
/// says so.
///
/// # Errors
///
/// 400 for an expression that cannot be used, 404 for an experiment that is not there.
#[utoipa::path(
    post,
    path = "/_plugins/_search_relevance/experiments/schedule",
    responses(
        (status = 200, description = "The `job_id`, which is the id of the experiment."),
        (status = 400, description = "The expression cannot be used."),
        (status = 404, description = "No such experiment.")
    )
)]
pub async fn create(ask: &Ask) -> Answer {
    let pretty = check(ask)?;
    let given = ask.read()?;
    let id = given.value("experimentId").as_str().unwrap_or_default();
    if id.is_empty() {
        return Err(wrong("Invalid or missing experiment Id"));
    }
    let cron = given.value("cronExpression").as_str().unwrap_or_default();
    let schedule = Schedule {
        cron: cron.to_owned(),
        user: ask.user.clone(),
    };
    check_cron(ask, &schedule)?;
    let access = ask.access()?;
    let found = access.get(Kind::Experiments, id).await;
    if found.map_err(OpenSearchError::from)?.is_none() {
        return Err(missing(id));
    }
    let now = now();
    let job = json!({
        "id": id, "enabled": true, "enabledTime": now, "lastUpdateTime": now, "timestamp": timestamp(),
        "schedule": schedule.shown(),
    });
    let before = edit(&ask.state, id, Some(schedule)).await?;
    access
        .put(Kind::Jobs, &job)
        .await
        .map_err(OpenSearchError::from)?;
    mark(&access, id, Some(id)).await?;
    let result = if before.is_some() {
        "UPDATED"
    } else {
        "CREATED"
    };
    Ok(render::json(
        &json!({"job_id": id, "job_result": result}),
        pretty,
    ))
}

/// Checks the expression of `schedule` and that its runs are not too close to each other.
fn check_cron(ask: &Ask, schedule: &Schedule) -> Result<(), Response> {
    if schedule.cron.is_empty() {
        return Err(wrong("cron expression cannot be null or empty"));
    }
    let first = schedule.next(now()).map_err(|_| {
        wrong(
            "failed to parse cron expression. For more information check out https://en.wikipedia.org/wiki/Cron. For example, \"12 * * * *\"",
        )
    })?;
    let first = first.ok_or_else(|| wrong("The cron expression names no time to come."))?;
    let least = settings::millis(&ask.state.node, settings::SCHEDULE_INTERVAL);
    let second = schedule.next(first).ok().flatten();
    if second.is_some_and(|second| second - first < least) {
        return Err(wrong(
            "The interval between scheduled experiment runs is too short.",
        ));
    }
    Ok(())
}

/// Says in the experiment `id`, if it is there, whether a `job` runs it.
async fn mark(access: &Access, id: &str, job: Option<&str>) -> Result<(), OpenSearchError> {
    let part = json!({"isScheduled": job.is_some(), "scheduledExperimentJobId": job});
    match access.change(Kind::Experiments, id, &part).await {
        Err(failed) if failed.status != 404 => Err(failed.into()),
        _ => Ok(()),
    }
}

/// Handles `GET /_plugins/_search_relevance/experiments/schedule`: all schedules, the newest first.
///
/// # Errors
///
/// 400 for a sort that cannot be used.
#[utoipa::path(
    get,
    path = "/_plugins/_search_relevance/experiments/schedule",
    responses((status = 200, description = "They are the hits of a search."))
)]
pub async fn list(ask: &Ask) -> Answer {
    check(ask)?;
    listed::list(ask, Kind::Jobs).await
}

/// Handles `GET /_plugins/_search_relevance/experiments/schedule/{id}`.
///
/// # Errors
///
/// 404 when the experiment has none.
#[utoipa::path(
    get,
    path = "/_plugins/_search_relevance/experiments/schedule/{id}",
    params(("id" = String, Path, description = "The experiment.")),
    responses(
        (status = 200, description = "It is the only hit of a search."),
        (status = 404, description = "The experiment has none.")
    )
)]
pub async fn get(ask: &Ask, id: &str) -> Answer {
    check(ask)?;
    listed::get(ask, Kind::Jobs, id).await
}

/// Handles `DELETE /_plugins/_search_relevance/experiments/schedule/{id}`: the experiment does not run again on its own.
///
/// # Errors
///
/// Those of the index.
#[utoipa::path(
    delete,
    path = "/_plugins/_search_relevance/experiments/schedule/{id}",
    params(("id" = String, Path, description = "The experiment.")),
    responses(
        (status = 200, description = "It is gone."),
        (status = 404, description = "The experiment has none.")
    )
)]
pub async fn delete(ask: &Ask, id: &str) -> Answer {
    let pretty = check(ask)?;
    let access = ask.access()?;
    edit(&ask.state, id, None).await?;
    let deleted = access.delete(Kind::Jobs, id).await;
    let deleted = deleted.map_err(OpenSearchError::from)?;
    mark(&access, id, None).await?;
    Ok(listed::answered(deleted, pretty))
}

#[cfg(test)]
mod tests;
