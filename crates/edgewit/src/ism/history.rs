//! Writes the history of what index policies did (ADR 0461) as OpenSearch does: to the index behind an alias, which is
//! rolled over, and deleted once it is old.

use axum::{Router, http::Method};
use edgewit_core::{
    engine::Engine,
    ism::history::{self, PREFIX, Rules, WRITE},
};
use serde_json::Value;

use crate::internal::{
    Failed, data_nodes,
    rolled::{Family, Looked, Since},
    send,
};

const FAMILY: Family = Family {
    write: WRITE,
    prefix: PREFIX,
    since: Since::Made,
};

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
    if FAMILY.written(engine).is_none() {
        let index = index(api, &history::get()).await;
        FAMILY.begin(api, engine, index, now).await?;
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
pub struct Tidier(Looked);

impl Tidier {
    /// Rolls the history over and deletes what is old, when that is due at `now`.
    pub async fn tidy(&mut self, api: &Router, engine: &Engine, now: i64) {
        let rules = history::get();
        if !engine.is_recovered() || !self.0.is_due(&rules.rolling, now) {
            return;
        }
        let becomes = (&rules.rolling, index(api, &rules).await);
        if let Err(failed) = FAMILY.tidy(api, engine, becomes, now).await {
            tracing::warn!("ISM: the history cannot be tidied: {}", failed.reason);
        }
    }
}
