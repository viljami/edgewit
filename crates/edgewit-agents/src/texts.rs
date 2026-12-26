//! The answers of the node as tools give them to models, in the words of OpenSearch's tools.

use std::fmt::Write as _;

use serde_json::{Value, json};

/// The first line of a list of indices.
const COLUMNS: &str = "row,health,status,index,uuid,pri(number of primary shards),rep(number of replica shards),\
                       docs.count(number of available documents),docs.deleted(number of deleted documents),\
                       store.size(store size of primary and replica shards),pri.store.size(store size of primary shards)";

/// The columns of `_cat/indices` that a list of indices has.
pub const CAT: &str =
    "health,status,index,uuid,pri,rep,docs.count,docs.deleted,store.size,pri.store.size";

/// What a search says that finds nothing.
pub const NO_MATCH: &str = "Can not get any match from search result.";

fn plain(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// What a tool says that finds no indices for `asked`, the parameter `name`.
#[must_use]
pub fn no_indices(name: &str, asked: Option<&String>) -> String {
    let asked = asked.map_or("null", String::as_str);
    format!("There were no results searching the {name} parameter [{asked}].")
}

/// The rows of `_cat/indices` as a table; `None` without any.
#[must_use]
pub fn indices(rows: &Value) -> Option<String> {
    let rows = rows.as_array().filter(|rows| !rows.is_empty())?;
    let mut text = format!("{COLUMNS}\n");
    for (row, at) in rows.iter().zip(1..) {
        let cells: Vec<String> = CAT.split(',').map(|name| plain(&row[name])).collect();
        let _ = writeln!(text, "{at},{}", cells.join(","));
    }
    Some(text)
}

/// `value` as Java writes its maps and lists.
fn java(value: &Value) -> String {
    let joined = |parts: Vec<String>| parts.join(", ");
    match value {
        Value::Object(fields) => {
            let fields = fields.iter();
            let fields = fields.map(|(name, value)| format!("{name}={}", java(value)));
            format!("{{{}}}", joined(fields.collect()))
        }
        Value::Array(values) => format!("[{}]", joined(values.iter().map(java).collect())),
        other => plain(other),
    }
}

/// Adds the settings in `value`, which is called `name`, each with its whole name.
fn flat(name: &str, value: &Value, lines: &mut Vec<String>) {
    let Value::Object(fields) = value else {
        lines.push(format!("{name}={}", java(value)));
        return;
    };
    for (part, value) in fields {
        let dot = if name.is_empty() { "" } else { "." };
        flat(&format!("{name}{dot}{part}"), value, lines);
    }
}

/// The mappings and the settings of each index in `found`, the answer of `GET /{index}`; `None` without any.
#[must_use]
pub fn mappings(found: &Value) -> Option<String> {
    let found = found.as_object().filter(|found| !found.is_empty())?;
    let mut text = String::new();
    for (index, about) in found {
        let _ = write!(text, "index: {index}\n\nmappings:\n");
        for (name, value) in about["mappings"].as_object().into_iter().flatten() {
            let _ = writeln!(text, "{name}={}", java(value));
        }
        text += "\n\nsettings:\n";
        let mut settings = Vec::new();
        flat("", &about["settings"], &mut settings);
        settings.sort_unstable();
        text += &settings.join("\n");
        text += "\n\n\n";
    }
    Some(text)
}

/// The hits of a search, one on each line, and its aggregations.
#[must_use]
pub fn hits(found: &Value) -> String {
    let mut text = String::new();
    for hit in found["hits"]["hits"].as_array().into_iter().flatten() {
        let shown = json!({
            "_index": hit["_index"], "_id": hit["_id"], "_score": hit["_score"], "_source": hit["_source"],
        });
        let _ = writeln!(text, "{shown}");
    }
    if let Some(aggregations) = found.get("aggregations").filter(|found| found.is_object()) {
        let gap = if text.is_empty() { "" } else { "\n" };
        let _ = write!(text, "{gap}{}", json!({"aggregations": aggregations}));
    }
    text
}

/// The hits of a search as a model gets them that is to answer from them.
#[must_use]
pub fn context(found: &Value) -> String {
    let mut text = String::new();
    for hit in found["hits"]["hits"].as_array().into_iter().flatten() {
        let _ = write!(
            text,
            "_id: {}\n_source: {}\n",
            plain(&hit["_id"]),
            hit["_source"]
        );
    }
    text
}

#[cfg(test)]
mod tests;
