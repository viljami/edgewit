//! The definition of a field with the parameters it leaves at their defaults: `include_defaults` of
//! `GET /{index}/_mapping/field/{fields}` (ADR 0257), as OpenSearch 3.10.1 lists them.

use serde_json::{Map, Value, json};

use crate::{
    mapping::{
        DEFAULT_DATE_FORMAT, Skips,
        join::PARENT,
        semantic::{
            ANALYZER, CHUNKING, DENSE, INFO_NAME, RAW, SEARCH_MODEL, SELECTION, SEMANTIC, SKIP,
            SPARSE,
        },
    },
    sketch::DEFAULT_PRECISION,
};

/// `definition`, its sub-fields included, with the defaults of its type under what it sets: `skips` has those of the index. An `alias`, a
/// `constant_keyword` and a type without a list in OpenSearch stay as they are.
#[must_use]
pub fn filled(definition: &Value, skips: Skips) -> Value {
    let kind = definition["type"].as_str().unwrap_or_default();
    let raw = definition[RAW].as_str().unwrap_or(kind);
    let Some(mut out) = of_type(raw, skips) else {
        return definition.clone();
    };
    if kind == SEMANTIC {
        let unset = [
            CHUNKING,
            DENSE,
            SELECTION,
            SEARCH_MODEL,
            ANALYZER,
            INFO_NAME,
            SPARSE,
        ];
        out.extend(unset.map(|name| (name.to_owned(), Value::Null)));
        out.insert(SKIP.to_owned(), false.into());
    }
    if let Some(set) = definition.as_object() {
        for (name, value) in set {
            match (out.get_mut(name), value) {
                // Of these, a field may set a part.
                (Some(Value::Object(under)), Value::Object(own)) => {
                    under.extend(own.clone());
                }
                _ => {
                    out.insert(name.clone(), value.clone());
                }
            }
        }
    }
    // A search uses the analyzer of the index, and a phrase that of the search.
    for (name, from) in [
        ("search_analyzer", "analyzer"),
        ("search_quote_analyzer", "search_analyzer"),
    ] {
        if out.contains_key(name) && definition[name].is_null() {
            out.insert(name.to_owned(), out[from].clone());
        }
    }
    if let Some(Value::Object(fields)) = out.get_mut("fields") {
        for field in fields.values_mut() {
            *field = filled(field, skips);
        }
    }
    Value::Object(out)
}

/// The derived field `definition` with its defaults under what it sets.
#[must_use]
pub fn of_derived(definition: &Value) -> Value {
    let mut out = json!({
        "format": DEFAULT_DATE_FORMAT, "ignore_malformed": false, "prefilter_field": "", "properties": {},
    });
    for (name, value) in definition.as_object().into_iter().flatten() {
        out[name] = value.clone();
    }
    out
}

/// The parameters of the type `kind` with their defaults.
fn of_type(kind: &str, skips: Skips) -> Option<Map<String, Value>> {
    let boosted = json!({"boost": 1.0});
    let column = json!({"index": true, "store": false, "doc_values": true});
    let checked = json!({"ignore_malformed": skips.malformed});
    let number = json!({"coerce": !skips.strict, "null_value": null, "skip_list": false});
    let date = json!({"format": DEFAULT_DATE_FORMAT, "locale": ""});
    let parts: Vec<Value> = match kind {
        "keyword" => vec![boosted, column, keyword()],
        "text" | "match_only_text" => vec![boosted, words(), text()],
        "search_as_you_type" => vec![words(), json!({"doc_values": false, "max_shingle_size": 3})],
        "long" | "integer" | "short" | "byte" | "double" | "float" | "half_float"
        | "scaled_float" | "unsigned_long" => vec![column, checked, number],
        "token_count" => vec![
            column,
            json!({"null_value": null, "skip_list": false, "enable_position_increments": true}),
        ],
        "version" => vec![column],
        "boolean" => vec![boosted, column, json!({"null_value": null})],
        "date" | "date_nanos" => vec![
            boosted,
            column,
            checked,
            date,
            json!({"null_value": null, "print_format": "strict_date_optional_time", "skip_list": false}),
        ],
        "ip" => vec![column, checked, json!({"null_value": null})],
        "geo_point" | "xy_point" => vec![
            boosted,
            column,
            checked,
            json!({"null_value": null, "ignore_z_value": true}),
        ],
        "geo_shape" => vec![
            boosted,
            column,
            checked,
            json!({"coerce": false, "ignore_z_value": true, "orientation": "RIGHT"}),
        ],
        "xy_shape" => vec![
            boosted,
            column,
            checked,
            json!({"doc_values": false, "coerce": false, "ignore_z_value": true, "orientation": "RIGHT"}),
        ],
        "date_range" => vec![
            boosted,
            column,
            checked,
            date,
            json!({"coerce": !skips.strict}),
        ],
        "integer_range" | "long_range" | "float_range" | "double_range" | "ip_range" => {
            vec![boosted, column, checked, json!({"coerce": !skips.strict})]
        }
        "binary" => vec![json!({"store": false, "doc_values": false})],
        "hll" => vec![json!({
            "precision": DEFAULT_PRECISION, "index": false, "store": false, "doc_values": true,
        })],
        "wildcard" => vec![json!({
            "doc_values": true, "ignore_above": i32::MAX, "normalizer": "default", "null_value": null,
        })],
        "rank_feature" | "rank_features" => vec![json!({"positive_score_impact": true})],
        "percolator" => vec![],
        "flat_object" | PARENT => vec![boosted, column],
        "shingle" | "prefix" | "parent_join" => {
            vec![boosted, column, json!({"doc_values": false})]
        }
        "completion" => vec![json!({
            "analyzer": "simple", "search_analyzer": "simple", "max_input_length": 50,
            "preserve_position_increments": true, "preserve_separators": true,
        })],
        _ => return None,
    };
    let mut out = Map::from_iter([("meta".to_owned(), json!({}))]);
    for part in parts {
        if let Value::Object(part) = part {
            out.extend(part);
        }
    }
    Some(out)
}

/// What `keyword` has beside the parameters of every column.
fn keyword() -> Value {
    json!({
        "eager_global_ordinals": false, "ignore_above": i32::MAX, "index_options": "docs", "normalizer": "default",
        "norms": false, "null_value": null, "similarity": null, "split_queries_on_whitespace": false,
        "use_similarity": false,
    })
}

/// What every type of text has.
fn words() -> Value {
    json!({
        "analyzer": "default", "search_analyzer": "default", "search_quote_analyzer": "default", "index": true,
        "store": false, "index_options": "positions", "norms": true, "similarity": null, "term_vector": "no",
    })
}

/// What `text` has besides.
fn text() -> Value {
    json!({
        "eager_global_ordinals": false, "fielddata": false, "index_phrases": false, "index_prefixes": null,
        "fielddata_frequency_filter": {"min": 0.0, "max": f64::from(i32::MAX), "min_segment_size": 0},
        "position_increment_gap": -1,
    })
}

#[cfg(test)]
mod tests;
