//! The `index_filter` of `_field_caps`: the indices that may have a document it matches (ADR 0301).

use axum::body::Bytes;
use edgewit_core::{
    catalog::IndexMeta,
    search::{
        can_match::{Known, can_match},
        query::Query,
        request,
    },
};
use serde_json::{Value, json};

use crate::{
    preference::Preference,
    search::{Sent, run},
    security::restrictions::Reader,
    state::AppState,
};

/// Those of `indices` in which a document can match `filter`.
pub(super) async fn matching(
    state: &AppState,
    reader: &Reader,
    indices: Vec<IndexMeta>,
    filter: &Query,
) -> Vec<IndexMeta> {
    let mut kept = Vec::new();
    for meta in indices {
        if matches(state, reader, &meta, filter).await {
            kept.push(meta);
        }
    }
    kept
}

/// Whether a document of the index of `meta` can match `filter`. As in OpenSearch, one that cannot be asked, for a date
/// that is none, has no such document.
async fn matches(state: &AppState, reader: &Reader, meta: &IndexMeta, filter: &Query) -> bool {
    let mut known = Known::new();
    loop {
        let asked = match can_match(filter, meta, &known) {
            Ok(found) => return found,
            Err(asked) => asked,
        };
        let Some(found) = finds(state, reader, meta, &asked).await else {
            return false;
        };
        known.push((asked, found));
    }
}

/// Whether `query` finds a document in the index of `meta`; `None` when the search fails.
async fn finds(state: &AppState, reader: &Reader, meta: &IndexMeta, query: &Value) -> Option<bool> {
    let raw = json!({"size": 0, "terminate_after": 1, "query": query}).to_string();
    let body = request::body(raw.as_bytes()).ok()?;
    let parsed = request::search(body.as_ref(), None, None).ok()?;
    let sent = Sent {
        index: meta.name.clone(),
        raw: Bytes::from(raw),
        reader: reader.clone(),
        preference: Preference::default(),
    };
    let cluster = state.cluster.as_ref();
    let found = run(&state.engine, cluster, parsed, sent).await.ok()?;
    found["hits"]["total"]["value"]
        .as_u64()
        .map(|total| total > 0)
}
