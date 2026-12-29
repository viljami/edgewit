//! The alerts in their indices: those that are open in one, those that are over in a history.

pub mod histories;
mod lines;

use axum::{Router, http::Method};
use edgewit_alerting::{
    alert::{Alert, HISTORY, OPEN, State},
    documents::{
        finding,
        position::{self, Positions},
    },
    run::MAX_ALERTS,
    trigger::Trigger,
};
use edgewit_core::{date_render, engine::Engine};
use edgewit_siem::correlation;
use serde_json::{Value, json};

pub use lines::{Lines, create};

use super::store::Monitors;
use crate::{
    internal::{Failed, send},
    sm_jobs::encode,
};

/// The indices of the alerts and findings of monitors, or of the detectors of security analytics.
#[derive(Debug)]
pub struct Shelf {
    /// The alerts that are open.
    open: &'static str,
    /// The start of the names of those with the alerts that are over.
    history: &'static str,
    /// The start of the names of those with the findings.
    findings: &'static str,
    /// The aliases of both to write to. Without them there is an index for each month.
    written: Option<(&'static str, &'static str)>,
}

pub static OF_MONITORS: Shelf = Shelf {
    open: OPEN,
    history: HISTORY,
    findings: finding::HISTORY,
    written: Some((histories::ALERTS, histories::FINDINGS)),
};

pub static OF_DETECTORS: Shelf = Shelf {
    open: ".opensearch-sap-alerts",
    history: ".opensearch-sap-alerts-history-",
    findings: ".opensearch-sap-findings-",
    written: None,
};

/// How long the detectors keep what they found.
const KEPT: i64 = 60 * 24 * 60 * 60 * 1000;

/// Finds alerts with the search `body`, in all their indices. Without the indices there are none.
pub async fn find(api: &Router, shelf: &Shelf, body: &Value) -> Result<Value, Failed> {
    let Shelf { open, history, .. } = shelf;
    let path = format!("/{open},{history}*/_search?ignore_unavailable=true&expand_wildcards=all");
    send(api.clone(), Method::POST, &path, Some(body)).await
}

/// Finds findings with the search `body`.
pub async fn find_findings(api: &Router, shelf: &Shelf, body: &Value) -> Result<Value, Failed> {
    let findings = shelf.findings;
    let path = format!("/{findings}*/_search?ignore_unavailable=true&expand_wildcards=all");
    send(api.clone(), Method::POST, &path, Some(body)).await
}

/// Finds pairs of findings with the search `body`.
pub async fn find_pairs(api: &Router, body: &Value) -> Result<Value, Failed> {
    let pairs = correlation::HISTORY;
    let path = format!("/{pairs}*/_search?ignore_unavailable=true&expand_wildcards=all");
    send(api.clone(), Method::POST, &path, Some(body)).await
}

/// The alerts of the monitor `id` that are not over.
pub async fn open(api: &Router, id: &str) -> Result<Vec<Alert>, Failed> {
    let body = json!({"query": {"term": {"monitor_id": id}}, "size": MAX_ALERTS});
    read(api, &OF_MONITORS, &body).await
}

/// Those that are `named` and whose `field` is `id`: of a monitor or a workflow.
pub async fn named(
    api: &Router,
    shelf: &Shelf,
    id: &str,
    (field, named): (&str, &[&str]),
) -> Result<Vec<Alert>, Failed> {
    let of_monitor = json!({"term": {field: id}});
    let query = json!({"bool": {"filter": [of_monitor, {"terms": {"id": named}}]}});
    read(api, shelf, &json!({"query": query, "size": MAX_ALERTS})).await
}

/// The open alerts of a document-level monitor that its next run may end: about failures, and of triggers that are none
/// of `triggers`. There can be any number of the others.
pub async fn passing(
    api: &Router,
    shelf: &Shelf,
    id: &str,
    triggers: &[&str],
) -> Result<Vec<Alert>, Failed> {
    let query = json!({"bool": {
        "filter": {"term": {"monitor_id": id}},
        "must_not": {"terms": {"trigger_id": triggers}},
    }});
    read(api, shelf, &json!({"query": query, "size": MAX_ALERTS})).await
}

/// How far the monitor `id` looked; `None` when nobody knows.
pub async fn positions(api: &Router, id: &str) -> Result<Option<Positions>, Failed> {
    let path = format!("/{}/_doc/{}", position::INDEX, encode(&Positions::id(id)));
    match send(api.clone(), Method::GET, &path, None).await {
        Ok(answer) => Ok(Some(Positions::read(&answer["_source"]))),
        Err(failed) if failed.status == 404 => Ok(None),
        Err(failed) => Err(failed),
    }
}

/// The alerts of the workflow `id` that are not over.
pub async fn of_workflow(api: &Router, id: &str) -> Result<Vec<Alert>, Failed> {
    let query = json!({"bool": {"filter": [of_workflows(), {"term": {"workflow_id": id}}]}});
    read(
        api,
        &OF_MONITORS,
        &json!({"query": query, "size": MAX_ALERTS}),
    )
    .await
}

/// The open alerts whose monitor or workflow is none of `known`, at most [`MAX_ALERTS`] of them.
pub async fn left_behind(api: &Router, known: &Monitors) -> Result<Vec<Alert>, Failed> {
    let monitors: Vec<&String> = known.monitors.keys().collect();
    let workflows: Vec<&String> = known.workflows.keys().collect();
    let of_none = json!({"bool": {
        "must_not": [of_workflows(), {"terms": {"monitor_id": monitors}}],
    }});
    let of_no_workflow = json!({"bool": {
        "filter": of_workflows(),
        "must_not": {"terms": {"workflow_id": workflows}},
    }});
    let query = json!({"bool": {"should": [of_none, of_no_workflow]}});
    read(
        api,
        &OF_MONITORS,
        &json!({"query": query, "size": MAX_ALERTS}),
    )
    .await
}

/// The open alerts whose detector is none of `known`, at most [`MAX_ALERTS`] of them.
pub async fn left_by_detectors(api: &Router, known: &Monitors) -> Result<Vec<Alert>, Failed> {
    let detectors: Vec<&String> = known.detectors.keys().collect();
    let query = json!({"bool": {"must_not": {"terms": {"monitor_id": detectors}}}});
    read(
        api,
        &OF_DETECTORS,
        &json!({"query": query, "size": MAX_ALERTS}),
    )
    .await
}

/// Finds the alerts of workflows, which have no monitor.
fn of_workflows() -> Value {
    json!({"term": {"monitor_id": ""}})
}

async fn read(api: &Router, shelf: &Shelf, body: &Value) -> Result<Vec<Alert>, Failed> {
    let path = format!("/{}/_search?ignore_unavailable=true", shelf.open);
    let answer = send(api.clone(), Method::POST, &path, Some(body)).await?;
    let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
    hits.map(|hit| serde_json::from_value(hit["_source"].clone()).map_err(Failed::without_answer))
        .collect()
}

/// Keeps `after`, which were `before`: writes those that changed, and moves those that are over into the history.
pub async fn save(
    api: &Router,
    engine: &Engine,
    shelf: &'static Shelf,
    (before, after): (&[Alert], &[Alert]),
    now: i64,
) -> Result<(), Failed> {
    let mut lines = Lines::on(shelf);
    lines.alerts(before, after, now)?;
    lines.write(api, engine).await
}

impl Shelf {
    /// Where the alerts go that are over at `now`.
    fn history_at(&self, now: i64) -> String {
        let written = self.written.map(|(alerts, _)| alerts.to_owned());
        written.unwrap_or_else(|| history_at(self.history, now))
    }

    /// Where the findings go that are found at `now`.
    fn findings_at(&self, now: i64) -> String {
        let written = self.written.map(|(_, findings)| findings.to_owned());
        written.unwrap_or_else(|| history_at(self.findings, now))
    }
}

/// The index for what is over at `now`, or was found then, below the name `start`: one for each month, by its first day.
fn history_at(start: &str, now: i64) -> String {
    format!("{start}{}.01-1", date_render::render("yyyy.MM", now))
}

/// The alerts of `open` whose trigger is none of `triggers` any more: they end.
pub fn without_trigger(open: &[Alert], triggers: &[Trigger], now: i64) -> Vec<Alert> {
    let is_gone = |alert: &&Alert| !triggers.iter().any(|one| one.id == alert.trigger_id);
    let mut gone: Vec<Alert> = open.iter().filter(is_gone).cloned().collect();
    for alert in &mut gone {
        alert.ends(State::Deleted, now);
    }
    gone
}

/// Ends the alerts whose monitor is gone, and deletes the months whose
/// alerts, findings and pairs of detectors are older than they are kept.
pub async fn tidy(api: &Router, engine: &Engine, known: &Monitors, now: i64) -> Result<(), Failed> {
    for (shelf, before) in [
        (&OF_MONITORS, left_behind(api, known).await?),
        (&OF_DETECTORS, left_by_detectors(api, known).await?),
    ] {
        let mut after = before.clone();
        for alert in &mut after {
            alert.ends(State::Deleted, now);
        }
        save(api, engine, shelf, (&before, &after), now).await?;
    }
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

/// Whether the index `name` has the alerts, findings or pairs of detectors of a month that ended longer before `now` than
/// they are kept.
fn is_old(name: &str, now: i64) -> bool {
    [
        OF_DETECTORS.history,
        OF_DETECTORS.findings,
        correlation::HISTORY,
    ]
    .into_iter()
    .any(|start| {
        // A month later than the oldest that is kept sorts after it.
        let oldest = history_at(start, now.saturating_sub(KEPT));
        name.starts_with(start) && name.len() == oldest.len() && *name < *oldest
    })
}

#[cfg(test)]
mod tests;
