//! The alerts in their indices: those that are open in one, those that are over in one for each month.

use axum::{Router, http::Method};
use edgewit_alerting::alert::{self, Alert, HISTORY, OPEN, State};
use edgewit_core::{date_render, engine::Engine};
use serde_json::{Value, json};

use crate::internal::{Failed, send};

/// How long alerts are kept after they are over.
const KEPT: i64 = 60 * 24 * 60 * 60 * 1000;

/// The most alerts that a monitor has at once.
pub const MAX_OPEN: usize = 10_000;

/// Finds alerts with the search `body`, in all their indices. Without the indices there are none.
pub async fn find(api: &Router, body: &Value) -> Result<Value, Failed> {
    let path = format!("/{OPEN},{HISTORY}*/_search?ignore_unavailable=true&expand_wildcards=all");
    send(api.clone(), Method::POST, &path, Some(body)).await
}

/// The alerts of the monitor `id` that are not over.
pub async fn open(api: &Router, id: &str) -> Result<Vec<Alert>, Failed> {
    let body = json!({"query": {"term": {"monitor_id": id}}, "size": MAX_OPEN});
    read(api, &body).await
}

/// The open alerts whose monitor is none of `known`, at most [`MAX_OPEN`] of them.
pub async fn left_behind(api: &Router, known: &[&String]) -> Result<Vec<Alert>, Failed> {
    let body = json!({
        "query": {"bool": {"must_not": {"terms": {"monitor_id": known}}}},
        "size": MAX_OPEN,
    });
    read(api, &body).await
}

async fn read(api: &Router, body: &Value) -> Result<Vec<Alert>, Failed> {
    let path = format!("/{OPEN}/_search?ignore_unavailable=true");
    let answer = send(api.clone(), Method::POST, &path, Some(body)).await?;
    let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
    hits.map(|hit| serde_json::from_value(hit["_source"].clone()).map_err(Failed::without_answer))
        .collect()
}

/// Keeps `after`, which were `before`: writes those that changed, and moves those that are over into the history.
pub async fn save(
    api: &Router,
    engine: &Engine,
    (before, after): (&[Alert], &[Alert]),
    now: i64,
) -> Result<(), Failed> {
    let changed: Vec<&Alert> = after
        .iter()
        .filter(|alert| !before.contains(alert))
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    let history = history_at(now);
    let mut lines = String::new();
    let mut line = |value: &Value| {
        lines.push_str(&value.to_string());
        lines.push('\n');
    };
    for alert in &changed {
        let index = if alert.is_over() {
            line(&json!({"delete": {"_index": OPEN, "_id": alert.id}}));
            &history
        } else {
            OPEN
        };
        line(&json!({"index": {"_index": index, "_id": alert.id}}));
        line(&serde_json::to_value(alert).map_err(Failed::without_answer)?);
    }
    create(api, engine, OPEN).await?;
    if changed.iter().any(|alert| alert.is_over()) {
        create(api, engine, &history).await?;
    }
    let path = "/_bulk?refresh=true";
    let answer = send(api.clone(), Method::POST, path, Some(&Value::String(lines))).await?;
    let items = answer["items"].as_array().into_iter().flatten();
    let mut errors = items.filter_map(|item| item["index"]["error"]["reason"].as_str());
    errors
        .next()
        .map_or(Ok(()), |error| Err(Failed::without_answer(error)))
}

/// Makes the index `name` unless it is there.
async fn create(api: &Router, engine: &Engine, name: &str) -> Result<(), Failed> {
    if engine.catalog().get(name).is_some() {
        return Ok(());
    }
    match send(
        api.clone(),
        Method::PUT,
        &format!("/{name}"),
        Some(&alert::index()),
    )
    .await
    {
        Err(failed) if !failed.reason.contains("already exists") => Err(failed),
        _ => Ok(()),
    }
}

/// The index for alerts that are over at `now`: one for each month, by its first day.
fn history_at(now: i64) -> String {
    format!("{HISTORY}{}.01-1", date_render::render("yyyy.MM", now))
}

/// Ends the alerts whose monitor is gone, and deletes the months whose alerts are older than [`KEPT`].
pub async fn tidy(
    api: &Router,
    engine: &Engine,
    known: &[&String],
    now: i64,
) -> Result<(), Failed> {
    let before = left_behind(api, known).await?;
    let mut after = before.clone();
    for alert in &mut after {
        alert.ends(State::Deleted, now);
    }
    save(api, engine, (&before, &after), now).await?;
    let indices = engine.catalog().list();
    for index in indices.iter().filter(|index| is_old(&index.name, now)) {
        send(
            api.clone(),
            Method::DELETE,
            &format!("/{}", index.name),
            None,
        )
        .await?;
    }
    Ok(())
}

/// Whether the index `name` has the alerts of a month that ended longer than [`KEPT`] before `now`.
fn is_old(name: &str, now: i64) -> bool {
    // A month later than the oldest that is kept sorts after it.
    let oldest = history_at(now - KEPT);
    name.starts_with(HISTORY) && name.len() == oldest.len() && *name < *oldest
}

#[cfg(test)]
mod tests;
