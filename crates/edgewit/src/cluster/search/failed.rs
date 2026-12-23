//! What a node's error means for the shards it was asked for: whether another copy may answer (ADR 0137), and how the
//! shards no copy of which did are reported (ADR 0139).

use axum::{
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

/// A shard no copy of which could be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedShard {
    pub index: String,
    pub number: u32,
    /// The last copy's node, when it had more searches than it lets wait.
    pub refusal: Option<Refusal>,
}

/// A node that refused a shard's search: its id, and its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub node: String,
    pub reason: String,
}

/// Marks an answer after which another copy of the shards may still answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Elsewhere {
    /// The node is gone or does not hold a shard it was asked for.
    Missing,
    /// The node has more searches than it lets wait: its words.
    Busy(String),
}

/// Whether, and why, another copy of the shards may answer where a node gave `response`.
pub(in crate::cluster) fn elsewhere(response: &Response) -> Option<&Elsewhere> {
    response.extensions().get()
}

/// A node's error, as the client gets it.
pub(in crate::cluster) fn failed(status: u16, body: String) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let elsewhere = why(status, &body);
    let headers = [(header::CONTENT_TYPE, "application/json; charset=UTF-8")];
    let mut response = (status, headers, body).into_response();
    if let Some(elsewhere) = elsewhere {
        response.extensions_mut().insert(elsewhere);
    }
    response
}

fn why(status: StatusCode, body: &str) -> Option<Elsewhere> {
    let body = serde_json::from_str::<Value>(body);
    match status {
        // Without a JSON body the node was not reached, or is not ready.
        StatusCode::SERVICE_UNAVAILABLE => body
            .map_or(true, |body| {
                body["error"]["type"] == "unavailable_shards_exception"
            })
            .then_some(Elsewhere::Missing),
        StatusCode::TOO_MANY_REQUESTS => {
            let cause = &body.ok()?["error"]["caused_by"];
            let reason = cause["reason"].as_str()?;
            (cause["type"] == REJECTED).then(|| Elsewhere::Busy(reason.to_owned()))
        }
        _ => None,
    }
}

const REJECTED: &str = "rejected_execution_exception";

fn cause(refusal: &Refusal) -> Value {
    json!({"type": REJECTED, "reason": refusal.reason})
}

/// OpenSearch's answer when no copy of any searched shard could be read in `phase`: a 429 when every one was refused.
pub(in crate::cluster) fn all_shards_failed(phase: &str, shards: &[FailedShard]) -> Response {
    shards_failed((phase, "all shards failed"), shards)
}

/// OpenSearch's answer to a search that wants every shard or none (`allow_partial_search_results=false`) and could not
/// read `shards`: a 503 that names those without a copy, else a 429.
pub(in crate::cluster) fn not_whole(shards: &[FailedShard], all: bool) -> Response {
    let missing: Vec<(String, u32)> = shards
        .iter()
        .filter(|shard| shard.refusal.is_none())
        .map(|shard| (shard.index.clone(), shard.number))
        .collect();
    if !missing.is_empty() {
        return crate::search::whole::missing(&missing);
    }
    let reason = if all {
        "all shards failed"
    } else {
        "Partial shards failure"
    };
    shards_failed(("query", reason), shards)
}

fn shards_failed((phase, reason): (&str, &str), shards: &[FailedShard]) -> Response {
    let refused: Vec<(&FailedShard, &Refusal)> = shards
        .iter()
        .filter_map(|shard| Some((shard, shard.refusal.as_ref()?)))
        .collect();
    let status = if refused.is_empty() || refused.len() < shards.len() {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::TOO_MANY_REQUESTS
    };
    // OpenSearch names each index and reason once.
    let mut grouped: Vec<(&FailedShard, &Refusal)> = Vec::new();
    for (shard, refusal) in refused {
        let known = grouped
            .iter()
            .any(|(other, words)| other.index == shard.index && words.reason == refusal.reason);
        if !known {
            grouped.push((shard, refusal));
        }
    }
    let mut error = json!({
        "root_cause": grouped.iter().map(|(_, refusal)| cause(refusal)).collect::<Vec<_>>(),
        "type": "search_phase_execution_exception",
        "reason": reason,
        "phase": phase,
        "grouped": true,
        "failed_shards": grouped
            .iter()
            .map(|(shard, refusal)| failure(shard, refusal))
            .collect::<Vec<_>>(),
    });
    if let Some((_, refusal)) = grouped.first() {
        error["caused_by"] = cause(refusal);
    }
    let body = json!({"error": error, "status": status.as_u16()});
    failed(status.as_u16(), body.to_string())
}

fn failure(shard: &FailedShard, refusal: &Refusal) -> Value {
    json!({
        "shard": shard.number,
        "index": shard.index,
        "node": refusal.node,
        "reason": cause(refusal),
    })
}

/// `_shards` of `successful` shards and the `failed` ones.
pub(in crate::cluster) fn shards_with_failures(failed: &[FailedShard], successful: u64) -> Value {
    let count = failed.len() as u64;
    let mut shards = json!({
        "total": successful + count,
        "successful": successful,
        "skipped": 0,
        "failed": count,
    });
    if !failed.is_empty() {
        shards["failures"] = failed
            .iter()
            .map(|shard| {
                let FailedShard {
                    index,
                    number,
                    refusal,
                } = shard;
                if let Some(refusal) = refusal {
                    return failure(shard, refusal);
                }
                json!({
                    "shard": number,
                    "index": index,
                    "node": Value::Null,
                    "reason": {
                        "type": "no_shard_available_action_exception",
                        "reason": format!("[{index}][{number}] primary shard is not active"),
                    },
                })
            })
            .collect();
    }
    shards
}

/// The answer of a search inside another one, which has no `_shards` to report its failures in.
///
/// # Errors
///
/// A 429 when a node refused a part of it: the numbers would be wrong without a word.
pub(in crate::cluster) fn whole(found: Value) -> Result<Value, Response> {
    let failures = found["_shards"]["failures"].as_array();
    let refused: Vec<FailedShard> = failures
        .into_iter()
        .flatten()
        .filter(|failure| failure["reason"]["type"] == REJECTED)
        .map(|failure| {
            let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            FailedShard {
                index: text(&failure["index"]),
                number: failure["shard"]
                    .as_u64()
                    .and_then(|number| number.try_into().ok())
                    .unwrap_or_default(),
                refusal: Some(Refusal {
                    node: text(&failure["node"]),
                    reason: text(&failure["reason"]["reason"]),
                }),
            }
        })
        .collect();
    if refused.is_empty() {
        Ok(found)
    } else {
        Err(all_shards_failed("query", &refused))
    }
}

#[cfg(test)]
mod tests;
