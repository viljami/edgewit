//! The answer of `_refresh`, `_flush`, `_forcemerge`, `_cache/clear` and the like: `_shards` counts every copy of every shard,
//! and names the failure of each index that has one, as OpenSearch does.

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit_core::{
    catalog::IndexMeta,
    engine::copies::{FailedCopy, Ran},
    shard::maintenance::segment_version,
};
use serde_json::{Map, Value, json};

use crate::{error::OpenSearchError, info::OPENSEARCH_VERSION, render};

/// The indices a node's answer is about, on the answer: the node that adds up the answers looks for their copies.
#[derive(Debug, Clone)]
pub(crate) struct Indices(pub Arc<Vec<IndexMeta>>);

/// How many copies an operation ran on, how many failed, and why.
#[derive(Debug, Default)]
pub(crate) struct Counted {
    pub done: u64,
    pub failed: u64,
    /// The first failure of each index, by its name: OpenSearch shows one.
    pub failures: BTreeMap<String, Failure>,
}

#[derive(Debug)]
pub(crate) struct Failure {
    pub shard: u64,
    pub status: StatusCode,
    /// The error's own fields.
    pub reason: Value,
}

/// What a failed copy does to an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    /// Nothing: a 200 that names the failures.
    Told,
    /// Gives it the failure's status, as OpenSearch's `_refresh` does.
    Status,
    /// Makes it a 409 that only counts, as OpenSearch's `_flush/synced` does.
    Synced,
    /// Nothing: a 200 that names the failures, and the updateable analyzers of the other indices.
    Analyzers,
    /// Nothing: a 200 that names the failures, and the versions of the other indices (`_upgrade`, ADR 0404).
    Upgraded,
}

impl Counted {
    /// Counts `copies` failed copies of `index`.
    pub(crate) fn fail(&mut self, index: &str, copies: u64, failure: Failure) {
        self.failed += copies;
        self.failures.entry(index.to_owned()).or_insert(failure);
    }

    /// The answer about `indices`. A copy that is on no node, or was moving, is neither successful nor failed.
    pub(crate) fn answer(self, indices: &[IndexMeta], style: Style, pretty: bool) -> Response {
        let total: u64 = indices
            .iter()
            .map(|meta| {
                let settings = &meta.settings;
                u64::from(settings.number_of_shards) * settings.copies()
            })
            .sum();
        let failed = self.failed.min(total);
        // A moving copy is on two nodes.
        let successful = self.done.min(total - failed);
        let more = match style {
            Style::Analyzers => {
                let refreshed = refreshed(indices, &self.failures);
                Some(("successful_refresh_details", refreshed))
            }
            Style::Upgraded => Some(("upgraded_indices", upgraded(indices, &self.failures))),
            _ => None,
        };
        let mut shards = json!({"total": total, "successful": successful, "failed": failed});
        let first = self.failures.values().next().map(|failure| failure.status);
        if first.is_some() && style != Style::Synced {
            shards["failures"] = self
                .failures
                .into_iter()
                .map(|(index, failure)| {
                    json!({
                        "shard": failure.shard,
                        "index": index,
                        "status": name(failure.status),
                        "reason": failure.reason,
                    })
                })
                .collect();
        }
        let code = match style {
            Style::Told | Style::Analyzers | Style::Upgraded => None,
            Style::Status => first,
            Style::Synced => (failed > 0).then_some(StatusCode::CONFLICT),
        };
        let code = code.unwrap_or(StatusCode::OK);
        let mut body = json!({"_shards": shards});
        if let Some((key, value)) = more {
            body[key] = value;
        }
        (code, render::json(&body, pretty)).into_response()
    }
}

/// The updateable analyzers of `indices` without one of `failures`.
fn refreshed(indices: &[IndexMeta], failures: &BTreeMap<String, Failure>) -> Value {
    let refreshed = indices
        .iter()
        .filter(|meta| !failures.contains_key(&meta.name));
    refreshed
        .map(|meta| {
            let analyzers: Vec<&str> = meta.mappings.analyzers.updateable().collect();
            json!({"index": meta.name, "refreshed_analyzers": analyzers})
        })
        .collect()
}

/// The versions that `indices` without one of `failures` are at.
fn upgraded(indices: &[IndexMeta], failures: &BTreeMap<String, Failure>) -> Value {
    let segments = segment_version();
    let upgraded = indices
        .iter()
        .filter(|meta| !failures.contains_key(&meta.name));
    let upgraded: Map<String, Value> = upgraded
        .map(|meta| {
            let versions = json!({
                "upgrade_version": OPENSEARCH_VERSION,
                "oldest_lucene_segment_version": segments,
            });
            (meta.name.clone(), versions)
        })
        .collect();
    upgraded.into()
}

/// This node's answer.
pub(crate) fn answer(ran: Ran, style: Style, pretty: bool) -> Response {
    let mut counted = Counted {
        done: ran.done,
        ..Counted::default()
    };
    for FailedCopy {
        index,
        shard,
        error,
    } in ran.failed
    {
        tracing::warn!("[{index}][{shard}] failed: {}", error.reason);
        let error = OpenSearchError::from(error);
        let failure = Failure {
            shard: shard.into(),
            status: error.status(),
            reason: error.cause().into(),
        };
        counted.fail(&index, 1, failure);
    }
    let mut response = counted.answer(&ran.indices, style, pretty);
    let indices = Indices(Arc::new(ran.indices));
    response.extensions_mut().insert(indices);
    response
}

/// `status` as OpenSearch names it, such as `INTERNAL_SERVER_ERROR`.
fn name(status: StatusCode) -> String {
    let reason = status.canonical_reason().unwrap_or_default();
    reason.to_uppercase().replace([' ', '-'], "_")
}

/// The status OpenSearch calls `wanted`.
pub(crate) fn named(wanted: &str) -> Option<StatusCode> {
    (400..600)
        .filter_map(|code| StatusCode::from_u16(code).ok())
        .find(|status| name(*status) == wanted)
}
