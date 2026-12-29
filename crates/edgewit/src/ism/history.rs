//! Writes the history of what index policies did (ADR 0461) as OpenSearch does: to the index behind an alias, which is
//! rolled over, and deleted once it is old.

use axum::{Router, http::Method};
use edgewit_core::{
    engine::Engine,
    ism::history::{self, PREFIX, Rules, WRITE},
};
use serde_json::{Value, json};

use crate::internal::{Failed, data_nodes, send};

/// Writes `steps`, each a document, and makes their index first when there is none.
///
/// # Errors
///
/// The index cannot be made, or a document not be written.
pub(crate) async fn keep(
    api: &Router,
    engine: &Engine,
    steps: &[Value],
    now: i64,
) -> Result<(), Failed> {
    if !is_there(engine) {
        let mut index = index(api, &history::get()).await;
        index["aliases"] = json!({WRITE: {}});
        let path = format!("/{}", history::index_at(now));
        send(api.clone(), Method::PUT, &path, Some(&index)).await?;
    }
    let lines = steps.iter().fold(String::new(), |lines, step| {
        lines + "{\"index\":{}}\n" + &step.to_string() + "\n"
    });
    let path = format!("/{WRITE}/_bulk");
    let answer = send(
        api.clone(),
        Method::POST,
        &path,
        Some(&Value::String(lines)),
    )
    .await?;
    let items = answer["items"].as_array().into_iter().flatten();
    let mut errors = items.filter_map(|item| item["index"]["error"]["reason"].as_str());
    errors
        .next()
        .map_or(Ok(()), |error| Err(Failed::without_answer(error)))
}

/// Whether there is an index to write to.
fn is_there(engine: &Engine) -> bool {
    let indices = engine.catalog().list();
    indices
        .iter()
        .any(|index| index.aliases.contains_key(WRITE))
}

/// What a new index of it has. It gets no more replicas than there are nodes for.
async fn index(api: &Router, rules: &Rules) -> Value {
    let others = data_nodes(api.clone()).await.saturating_sub(1);
    history::index(&Rules {
        replicas: rules
            .replicas
            .min(i32::try_from(others).unwrap_or(i32::MAX)),
        ..*rules
    })
}

/// When the indices of the history were last looked at.
#[derive(Debug, Default)]
pub struct Tidier(Option<i64>);

impl Tidier {
    /// Rolls the history over and deletes what is old, when that is due at `now`.
    pub async fn tidy(&mut self, api: &Router, engine: &Engine, now: i64) {
        let every = i64::try_from(history::get().every.as_millis()).unwrap_or(i64::MAX);
        let is_early = |last: i64| now.saturating_sub(last) < every;
        if !engine.is_recovered() || self.0.is_some_and(is_early) {
            return;
        }
        self.0 = Some(now);
        if let Err(failed) = tidy(api, engine, now).await {
            tracing::warn!("ISM: the history cannot be tidied: {}", failed.reason);
        }
    }
}

/// Rolls the history over when its newest index is full or old at `now`, and deletes those that were made longer ago than
/// they are kept.
///
/// # Errors
///
/// An index cannot be rolled over or deleted.
pub(crate) async fn tidy(api: &Router, engine: &Engine, now: i64) -> Result<(), Failed> {
    let rules = history::get();
    let next = history::index_at(now);
    // There is one new index a day at most, as its name says.
    if rules.enabled && is_there(engine) && engine.catalog().get(&next).is_none() {
        let mut body = index(api, &rules).await;
        body["conditions"] = json!({
            "max_docs": rules.most,
            "max_age": format!("{}ms", rules.oldest.as_millis()),
        });
        let path = format!("/{WRITE}/_rollover/{next}");
        send(api.clone(), Method::POST, &path, Some(&body)).await?;
    }
    let kept = i64::try_from(rules.kept.as_millis()).unwrap_or(i64::MAX);
    let oldest = u64::try_from(now.saturating_sub(kept)).unwrap_or_default();
    for index in engine.catalog().list() {
        let is_written = rules.enabled && index.aliases.contains_key(WRITE);
        if index.name.starts_with(PREFIX) && index.creation_date < oldest && !is_written {
            let path = format!("/{}", index.name);
            send(api.clone(), Method::DELETE, &path, None).await?;
        }
    }
    Ok(())
}
