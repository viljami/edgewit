//! `top_hits` of objects over the nodes of a cluster (ADR 0357), as query DSL: what `aggs::top_hits` in `edgewit-core`
//! builds as a query on one node.

use axum::response::Response;
use edgewit_core::{
    aggs::top_hits::{
        objects::{NAME, Pages},
        scope::{Level, Scope as Bucket},
    },
    fields,
    mapping::FieldType,
    search::{
        nested::{inner_hits::UNLIMITED, is_under},
        request::{SearchRequest, is_default},
    },
};
use serde_json::{Map, Value, json};

use super::{Scope, search};

/// The most hits that a request can ask for.
const EVERY: i32 = i32::MAX;

/// The best objects of a bucket of `total` objects, as `options`, read as `request`, ask for them.
pub(super) async fn top_hits(
    scope: Scope<'_>,
    within: &Bucket<Value>,
    (request, options): (&SearchRequest, &Value),
    total: &Value,
) -> Result<Value, Response> {
    let mut pages = Pages::new(request, |field| is_address(scope, field));
    if total.as_u64() == Some(0) {
        return Ok(pages.shown(total));
    }
    let hits = shown(scope.request, within, request, options);
    let outer = || json!({"name": NAME, UNLIMITED: true, "size": EVERY, "_source": false});
    let conditions = within.showing(hits, outer);
    let mut body = Map::new();
    for key in ["version", "explain"] {
        if let Some(value) = options.get(key) {
            body.insert(key.to_owned(), value.clone());
        }
    }
    body.insert("_source".to_owned(), json!(false));
    if !is_default(&request.sort) {
        let sort = by_objects(&options["sort"], within.levels());
        body.insert("sort".to_owned(), sort.into());
        body.insert("track_scores".to_owned(), json!(true));
    }
    loop {
        body.insert("size".to_owned(), json!(pages.size));
        let mut found = search(scope, &conditions, body.clone()).await?;
        let hits = &mut found["hits"];
        let max_score = hits["max_score"].take();
        let Value::Array(hits) = hits["hits"].take() else {
            return Ok(pages.shown(total));
        };
        if !pages.take(hits, max_score) {
            return Ok(pages.shown(total));
        }
    }
}

/// Whether `field` has addresses in one of the indices of `scope`.
fn is_address(scope: Scope<'_>, field: &str) -> bool {
    let catalog = scope.nodes.1.catalog();
    let names = catalog.resolve(scope.index).unwrap_or_default();
    let mut metas = names.iter().filter_map(|name| catalog.get(name));
    metas.any(|meta| matches!(fields::lookup(&meta.mappings, field), Some(FieldType::Ip)))
}

/// The `inner_hits` that show the objects of a document.
fn shown(base: &Value, within: &Bucket<Value>, request: &SearchRequest, options: &Value) -> Value {
    let mut hits = options.as_object().cloned().unwrap_or_default();
    for key in [
        "from",
        "version",
        "seq_no_primary_term",
        "explain",
        "track_scores",
    ] {
        hits.remove(key);
    }
    let size = request.from.saturating_add(request.size);
    hits.insert("size".to_owned(), json!(size));
    hits.insert("name".to_owned(), json!(NAME));
    hits.insert(UNLIMITED.to_owned(), json!(true));
    if let Some(sort) = hits.remove("sort") {
        let own = entries(&sort)
            .into_iter()
            .filter(|(name, _)| name != "_score");
        let own: Vec<Value> = own.map(|(name, how)| json!({ name: how })).collect();
        hits.insert("sort".to_owned(), own.into());
    }
    if let (Some(Value::Object(highlight)), Some(level)) =
        (hits.get_mut("highlight"), within.levels().last())
    {
        highlight.entry("highlight_query").or_insert_with(|| {
            let mut looked_for = Vec::new();
            about(&base["query"], &level.path, &mut looked_for);
            if looked_for.is_empty() {
                json!({"match_none": {}})
            } else {
                json!({"bool": {"should": looked_for}})
            }
        });
    }
    hits.into()
}

/// The entries of `sort`, each a name and how to sort by it: an order or parameters.
fn entries(sort: &Value) -> Vec<(String, Value)> {
    match sort {
        Value::Array(sorts) => sorts.iter().flat_map(entries).collect(),
        Value::Object(fields) => fields.clone().into_iter().collect(),
        Value::String(field) => {
            let order = if field == "_score" { "desc" } else { "asc" };
            vec![(field.clone(), json!(order))]
        }
        _ => Vec::new(),
    }
}

/// `sort` for documents: each by the first of its objects at the last of `levels`, and documents with equal ones in
/// the order they were written in.
fn by_objects(sort: &Value, levels: &[Level<Value>]) -> Vec<Value> {
    let path = levels.last().map_or("", |level| &level.path);
    let own = entries(sort).into_iter().map(|(name, how)| {
        if ["_score", "_doc", "_index"].contains(&name.as_str()) {
            return json!({ name: how });
        }
        let mut how = match how {
            Value::Object(how) => how,
            order => Map::from_iter([("order".to_owned(), order)]),
        };
        let inside = older(&mut how).map(|among| {
            let inside = among["path"].as_str();
            if inside.is_some_and(|inside| is_under(inside, path)) {
                among
            } else {
                // The objects are none of their own, so none has a value.
                json!({"path": path, "filter": {"match_none": {}}})
            }
        });
        let among = levels.iter().rev().fold(inside, |nested, level| {
            let mut among = json!({"path": level.path, "filter": level.query()});
            if let Some(nested) = nested {
                among["nested"] = nested;
            }
            Some(among)
        });
        how.extend(among.map(|among| ("nested".to_owned(), among)));
        json!({ name: how })
    });
    own.chain([json!({"_doc": "asc"})]).collect()
}

/// Takes `nested` out of `how`, or what the older names say of it.
fn older(how: &mut Map<String, Value>) -> Option<Value> {
    let filter = how.remove("nested_filter");
    let path = how.remove("nested_path");
    how.remove("nested").or_else(|| {
        let mut among = json!({"path": path?});
        if let Some(filter) = filter {
            among["filter"] = filter;
        }
        Some(among)
    })
}

/// Adds what `query` looks for in the objects at `path`.
fn about(query: &Value, path: &str, found: &mut Vec<Value>) {
    match query {
        Value::Array(queries) => {
            for query in queries {
                about(query, path, found);
            }
        }
        Value::Object(parts) => {
            for (name, part) in parts {
                match name.as_str() {
                    "must_not" => {}
                    "nested" if part["path"] == path => found.push(part["query"].clone()),
                    _ => about(part, path, found),
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests;
