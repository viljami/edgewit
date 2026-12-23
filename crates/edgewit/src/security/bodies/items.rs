//! `_bulk`, `_mget` and `_msearch`: denied items are taken out and answered with a 403 at their place. A `_bulk`
//! update of an index under document- or field-level security is denied as OpenSearch denies it.

use axum::{
    body::Bytes,
    http::request::Parts,
    middleware::Next,
    response::{IntoResponse, Response},
};
use edgewit_core::bulk::Parser;
use edgewit_security::Subject;
use serde_json::{Value, json};

use super::{Layer, denied, missing, run, run_and_merge};
use crate::{
    error::OpenSearchError,
    render,
    security::restrictions::{UPDATE_REFUSED, restricted},
};

pub const BULK_ITEM: &str = "indices:data/write/bulk[s]";
const MGET_ITEM: &str = "indices:data/read/mget[shard]";
const SEARCH: &str = "indices:data/read/search";

/// One `_bulk` operation: its byte range in the body, and its answer when denied.
struct Operation {
    range: std::ops::Range<usize>,
    denied: Option<Value>,
}

/// `_bulk`. Lines are parsed as the handler parses them ([`Parser`]); at a line that does not parse, the rest of the
/// body is passed on as it is, so the handler refuses it at the same line, and no operation after it runs.
pub async fn bulk(
    layer: &Layer,
    subject: &Subject,
    default_index: Option<String>,
    parts: Parts,
    bytes: Bytes,
    next: Next,
) -> Response {
    let mut parser = Parser::new(default_index);
    let mut operations = Vec::new();
    let mut start = 0;
    let mut position = 0;
    while let Some(end) = bytes[position..].iter().position(|&byte| byte == b'\n') {
        let line_end = position + end;
        let Ok(parsed) = parser.line(&String::from_utf8_lossy(&bytes[position..line_end])) else {
            break;
        };
        position = line_end + 1;
        if let Some(operation) = parsed {
            let lacking = missing(layer, subject, BULK_ITEM, &operation.index, true);
            let error = if !lacking.is_empty() {
                Some(denied(subject, &lacking)["error"].clone())
            } else if operation.action.as_str() == "update"
                && restricted(layer.engine.catalog(), subject, &operation.index).is_some()
            {
                Some(OpenSearchError::security(UPDATE_REFUSED).body()["error"].clone())
            } else {
                None
            };
            let denied = error.map(|error| {
                let id = operation
                    .id
                    .clone()
                    .or_else(|| edgewit_core::id::document().ok());
                let item =
                    json!({"_index": operation.index, "_id": id, "status": 403, "error": error});
                json!({ operation.action.as_str(): item })
            });
            operations.push(Operation {
                range: start..position,
                denied,
            });
            start = position;
        }
    }
    if operations
        .iter()
        .all(|operation| operation.denied.is_none())
    {
        return run(parts, bytes, next).await;
    }
    let mut kept = Vec::with_capacity(bytes.len());
    let mut answers = Vec::new();
    for (at, operation) in operations.into_iter().enumerate() {
        match operation.denied {
            Some(answer) => answers.push((at, answer)),
            None => kept.extend_from_slice(&bytes[operation.range]),
        }
    }
    let rest = &bytes[start..];
    if kept.is_empty() && rest.iter().all(u8::is_ascii_whitespace) {
        let items: Vec<Value> = answers.into_iter().map(|(_, answer)| answer).collect();
        return render::json(
            &json!({"took": 0, "errors": true, "items": items}),
            super::is_pretty(&parts.uri),
        );
    }
    kept.extend_from_slice(rest);
    run_and_merge(parts, kept, next, "items", answers, |answer| {
        answer["errors"] = Value::Bool(true);
    })
    .await
}

/// `_mget`: `docs` with `_index` (or the path's index), or `ids` of the path's index. A body this does not read is
/// passed on: the handler refuses the whole request before reading any document.
pub async fn mget(
    layer: &Layer,
    subject: &Subject,
    default_index: Option<&str>,
    parts: Parts,
    bytes: Bytes,
    next: Next,
) -> Response {
    let Ok(Value::Object(mut body)) = serde_json::from_slice::<Value>(&bytes) else {
        return run(parts, bytes, next).await;
    };
    let mut answers = Vec::new();
    for key in ["docs", "ids"] {
        let Some(Value::Array(items)) = body.get_mut(key) else {
            continue;
        };
        let mut position = 0;
        items.retain(|item| {
            let index = item
                .get("_index")
                .and_then(Value::as_str)
                .or(default_index)
                .unwrap_or_default();
            let lacking = if index.is_empty() {
                Vec::new()
            } else {
                missing(layer, subject, MGET_ITEM, index, false)
            };
            position += 1;
            if lacking.is_empty() {
                return true;
            }
            let id = item.get("_id").unwrap_or(item).clone();
            let error = denied(subject, &lacking)["error"].clone();
            answers.push((
                position - 1,
                json!({"_index": index, "_id": id, "error": error}),
            ));
            false
        });
    }
    if answers.is_empty() {
        return run(parts, bytes, next).await;
    }
    let left = ["docs", "ids"]
        .iter()
        .filter_map(|key| body.get(*key).and_then(Value::as_array))
        .map(Vec::len)
        .sum::<usize>();
    if left == 0 {
        let docs: Vec<Value> = answers.into_iter().map(|(_, answer)| answer).collect();
        return render::json(&json!({ "docs": docs }), super::is_pretty(&parts.uri));
    }
    let body = serde_json::to_vec(&Value::Object(body)).unwrap_or_default();
    run_and_merge(parts, body, next, "docs", answers, |_| {}).await
}

/// `_msearch`: header and body line pairs. A body the handler would refuse (not ending in a newline, a header that is
/// not a JSON object) is passed on as it is: the handler refuses all of it before running any search.
pub async fn msearch(
    layer: &Layer,
    subject: &Subject,
    default_index: Option<&str>,
    parts: Parts,
    bytes: Bytes,
    next: Next,
) -> Response {
    let text = String::from_utf8_lossy(&bytes);
    if text.trim().is_empty() || !text.ends_with('\n') {
        return run(parts, bytes, next).await;
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = String::with_capacity(text.len());
    let mut answers = Vec::new();
    for (at, pair) in lines.chunks_exact(2).enumerate() {
        let Some(index) = header_index(pair[0], default_index.unwrap_or("_all")) else {
            return run(parts, bytes, next).await;
        };
        let lacking = missing(layer, subject, SEARCH, &index, false);
        if lacking.is_empty() {
            kept.push_str(pair[0]);
            kept.push('\n');
            kept.push_str(pair[1]);
            kept.push('\n');
        } else {
            answers.push((at, denied(subject, &lacking)));
        }
    }
    if answers.is_empty() {
        return run(parts, bytes, next).await;
    }
    if kept.is_empty() {
        let responses: Vec<Value> = answers.into_iter().map(|(_, answer)| answer).collect();
        return render::json(
            &json!({"took": 0, "responses": responses}),
            super::is_pretty(&parts.uri),
        );
    }
    run_and_merge(parts, kept.into_bytes(), next, "responses", answers, |_| {}).await
}

/// The indices a `_msearch` header names, as the handler reads them; `None` for a header it refuses.
fn header_index(line: &str, default: &str) -> Option<String> {
    if line.trim().is_empty() {
        return Some(default.to_owned());
    }
    let header: Value = serde_json::from_str(line).ok()?;
    let header = header.as_object()?;
    let index = match header.get("index").or_else(|| header.get("indices")) {
        Some(Value::String(name)) => name.clone(),
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(","),
        _ => default.to_owned(),
    };
    crate::wildcards::in_header(header, index).ok()
}

/// A whole-request 403, for callers that refuse instead of filtering.
pub fn refuse(subject: &Subject, actions: &[&str]) -> Response {
    let actions: Vec<&str> = actions.to_vec();
    super::forbidden(actions, &subject.user).into_response()
}
