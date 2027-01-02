//! `_bulk`, `_mget` and `_msearch`: denied items are taken out and answered with a 403 at their place. A `_bulk`
//! update of an index under document- or field-level security is denied as OpenSearch denies it.

use axum::{
    body::Bytes,
    http::request::Parts,
    middleware::Next,
    response::{IntoResponse, Response},
};
use edgewit_core::bulk::{Action, Parser};
use edgewit_security::Subject;
use serde_json::{Map, Value, json};

use super::{Layer, denied, indices, missing, run, run_and_merge};
use crate::{
    error::OpenSearchError,
    msearch::header::{self, Header},
    render,
    search::pit,
    security::{
        audit::items::Told,
        permitted,
        restrictions::{UPDATE_REFUSED, refuse_write, restricted},
    },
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
    let mut told = Told::begin();
    while let Some(end) = bytes[position..].iter().position(|&byte| byte == b'\n') {
        let line_end = position + end;
        let Ok(parsed) = parser.line(&String::from_utf8_lossy(&bytes[position..line_end])) else {
            break;
        };
        position = line_end + 1;
        if let Some(operation) = parsed {
            let catalog = layer.engine.catalog();
            let index = &operation.index;
            let lacking = indices::missing(catalog, &subject.privileges, BULK_ITEM, index, true);
            let text = &bytes[start..position];
            told.tell(catalog, &operation, text, lacking.is_empty());
            let error = if !lacking.is_empty() {
                Some(denied(subject, &lacking)["error"].clone())
            } else if operation.action.as_str() == "update"
                && restricted(layer.engine.catalog(), subject, &operation.index).is_some()
            {
                Some(OpenSearchError::security(UPDATE_REFUSED).body()["error"].clone())
            } else {
                let write = match operation.action {
                    Action::Delete => "DeleteRequest",
                    _ => "IndexRequest",
                };
                refuse_write(layer.engine.catalog(), subject, &operation.index, write)
                    .err()
                    .map(|refused| OpenSearchError::from(refused).body()["error"].clone())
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
    told.record();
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
    let mut changed = false;
    for (at, pair) in lines.chunks_exact(2).enumerate() {
        let default = default_index.unwrap_or("_all");
        let Ok(read) = header::read(pair[0], default) else {
            return run(parts, bytes, next).await;
        };
        let allowed = {
            let (catalog, privileges) = (layer.engine.catalog(), &subject.privileges);
            indices::missing(catalog, privileges, SEARCH, &read.index, false).is_empty()
        };
        let narrowed = if allowed {
            None
        } else {
            on_permitted(layer, subject, pair, &read)
        };
        if allowed || narrowed.is_some() {
            changed |= narrowed.is_some();
            kept.push_str(narrowed.as_deref().unwrap_or(pair[0]));
            kept.push('\n');
            kept.push_str(pair[1]);
            kept.push('\n');
        } else {
            let lacking = missing(layer, subject, SEARCH, &read.index, false);
            answers.push((at, denied(subject, &lacking)));
        }
    }
    if answers.is_empty() && !changed {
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

/// The header of the search `pair`, which `header` was read from, on the indices `subject` may search, where the
/// configuration lets it leave out the others (ADR 0362). A search of a point in time names none.
fn on_permitted(
    layer: &Layer,
    subject: &Subject,
    pair: &[&str],
    header: &Header,
) -> Option<String> {
    if !header.names_indices
        && matches!(
            pit::take(&Bytes::copy_from_slice(pair[1].as_bytes())),
            Ok(Some(_))
        )
    {
        return None;
    }
    let index = permitted::of(layer, subject, SEARCH, &header.index)?;
    let mut line = match serde_json::from_str(pair[0]) {
        Ok(Value::Object(line)) => line,
        _ => Map::new(),
    };
    line.remove("indices");
    line.insert("index".to_owned(), index.into());
    Some(Value::Object(line).to_string())
}

/// A whole-request 403, for callers that refuse instead of filtering.
pub fn refuse(subject: &Subject, actions: &[&str]) -> Response {
    let actions: Vec<&str> = actions.to_vec();
    super::forbidden(actions, &subject.user).into_response()
}
