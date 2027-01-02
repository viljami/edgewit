//! What `compare` does differently for Quickwit: its own index API, a doc mapping in place of the OpenSearch
//! mapping, and one field rename, because Quickwit has no multi-fields (`request.raw` becomes `request_raw`).
//! Searches and `_bulk` go through its Elasticsearch-compatible API under `/api/v1/_elastic`.
//! <https://quickwit.io/docs/reference/es_compatible_api>

use serde_json::{Value, json};

use crate::{
    sensors,
    workload::{self, Kind},
};

/// Where Quickwit serves the Elasticsearch-compatible API.
pub const ELASTIC: &str = "/api/v1/_elastic";

/// Words as OpenSearch's `standard` tokenizer (Unicode word boundaries) splits this corpus: letters, digits and `_`,
/// joined across `.`, `'` or `:` between two letters and `.`, `,` or `;` between two digits (`team_bkgd.gif` and
/// `1.0` stay whole, `11187.gif` splits). It gave the same tokens as OpenSearch's `_analyze` for 2,333 of 2,333
/// sampled `request` values. Quickwit's `default` tokenizer splits at every punctuation mark, so `match` searches
/// would find other documents than OpenSearch does.
const STANDARD: &str = r"(?:\p{L}(?:['.:]\p{L})+|\p{N}(?:[.,;]\p{N})+|[\p{L}\p{N}_])+";

/// The `POST /api/v1/indexes` body: the workload's mapping in Quickwit's terms. `@timestamp` is the index's
/// timestamp field, `request` is split like OpenSearch's `standard` analyzer splits it, keyword fields use the `raw`
/// tokenizer, and every field a search sorts or aggregates on is fast.
/// A five-second commit timeout makes documents searchable about as soon as OpenSearch's one-second refresh does.
#[must_use]
pub fn index_body(kind: Kind) -> String {
    let mut fields = vec![json!({
        "name": "@timestamp", "type": "datetime", "input_formats": ["rfc3339", "unix_timestamp"],
        "output_format": "unix_timestamp_secs", "fast_precision": "seconds", "fast": true
    })];
    let searched = match kind {
        Kind::Logs => {
            fields.extend([
                json!({"name": "clientip", "type": "ip", "fast": true}),
                json!({"name": "request", "type": "text", "tokenizer": "standard", "record": "position"}),
                json!({"name": "request_raw", "type": "text", "tokenizer": "raw", "fast": true}),
                json!({"name": "status", "type": "i64", "fast": true}),
                json!({"name": "size", "type": "i64", "fast": true}),
            ]);
            "request"
        }
        Kind::Readings => {
            fields.extend(sensors::field_mappings());
            "room"
        }
    };
    json!({
        "version": "0.9",
        "index_id": workload::INDEX,
        "doc_mapping": {
            "mode": "strict",
            "timestamp_field": "@timestamp",
            "tokenizers": [{"name": "standard", "type": "regex", "pattern": STANDARD, "filters": ["lower_caser"]}],
            "field_mappings": fields
        },
        "indexing_settings": {"commit_timeout_secs": 5},
        "search_settings": {"default_search_fields": [searched]}
    })
    .to_string()
}

/// One corpus line with `request` copied to `request_raw`, Quickwit's stand-in for the `request.raw` sub-field.
///
/// # Errors
///
/// A line that is not a JSON object.
pub fn document(line: &str) -> Result<String, String> {
    let mut document: Value =
        serde_json::from_str(line).map_err(|err| format!("corpus line: {err}"))?;
    let object = document
        .as_object_mut()
        .ok_or_else(|| "corpus line: not an object".to_owned())?;
    if let Some(request) = object.get("request").cloned() {
        object.insert("request_raw".to_owned(), request);
    }
    Ok(document.to_string())
}

/// A search body with every `request.raw` field name renamed to `request_raw`.
#[must_use]
pub fn search_body(body: &str) -> String {
    body.replace("\"request.raw\"", "\"request_raw\"")
}

#[cfg(test)]
mod tests;
