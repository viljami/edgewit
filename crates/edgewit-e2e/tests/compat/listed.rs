//! Lists of what OpenSearch 3.10.1 answered, which Edgewit's own tests read too.

use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    refused_definitions,
};

/// The cases called `name` in `list`.
pub fn cases(list: &str, name: &str) -> Vec<Value> {
    let mut list: Value = serde_json::from_str(list).unwrap();
    let Value::Array(cases) = list[name].take() else {
        panic!("no {name}")
    };
    cases
}

/// Refuses `others`, the cases with another answer than the list's.
pub fn none(others: &[String]) {
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// What a list has of an `error` of a search or a mapping: its type, reason and place, and its causes.
pub fn told(error: &Value) -> Value {
    let mut told = part(error, &["type", "reason", "line", "col"]);
    if let Some(cause) = error.get("caused_by") {
        told.insert("caused_by".to_owned(), self::told(cause));
    }
    Value::Object(told)
}

/// What a list has of the `error` of a processor.
pub fn of_processor(error: &Value) -> Value {
    let kept = [
        "type",
        "reason",
        "processor_type",
        "property_name",
        "processor_tag",
    ];
    Value::Object(part(error, &kept))
}

fn part(error: &Value, kept: &[&str]) -> Map<String, Value> {
    let kept = kept.iter().filter_map(|name| {
        let value = error.get(name)?;
        Some(((*name).to_owned(), value.clone()))
    });
    kept.collect()
}

/// Runs the processor of each case that `list` has under `ingest` on its document.
pub async fn documents_are_changed(list: &str) {
    let mut others = Vec::new();
    for case in cases(list, "ingest") {
        let body = json!({"pipeline": {"processors": [case["processor"]]}, "docs": [case["doc"]]});
        let path = "/_ingest/pipeline/_simulate";
        let (status, answer) = call("POST", path, Some(&body.to_string())).await;
        let result = &answer["docs"][0];
        let found = if let Some(error) = answer.get("error") {
            json!({"status": status.as_u16(), "error": of_processor(error)})
        } else if let Some(error) = result.get("error") {
            json!({"error": of_processor(error)})
        } else {
            let doc = &result["doc"];
            json!({"routing": doc["_routing"], "source": doc["_source"]})
        };
        if found != case["answer"] {
            others.push(format!("{case}\n  {found}"));
        }
    }
    none(&others);
}

/// Runs each aggregation of `list` on its documents, in an index whose name starts with `name` (in the list: `items`).
pub async fn aggregations_answer(list: &str, name: &str) {
    let name = unique_name(name);
    let list = list.replace(r#""_index": "items""#, &format!(r#""_index": "{name}""#));
    let list: Value = serde_json::from_str(&list).unwrap();
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": list["mappings"]});
    put_index(&name, Some(&body)).await;
    for (id, document) in list["documents"].as_array().unwrap().iter().enumerate() {
        let path = format!("/{name}/_doc/{id}");
        call("PUT", &path, Some(&document.to_string())).await;
    }
    ok("POST", &format!("/{name}/_refresh"), None).await;

    let mut others = Vec::new();
    for case in list["answers"].as_array().unwrap() {
        let (agg, expected) = (&case[0], &case[1]);
        let mut body = json!({"size": 0, "aggs": {"a": agg}});
        if let Some(query) = list.get("query") {
            body["query"] = query.clone();
        }
        let body = body.to_string();
        let (_, answer) = call("POST", &format!("/{name}/_search"), Some(&body)).await;
        let found = answer.get("error").map_or_else(
            || answer["aggregations"]["a"].clone(),
            |error| {
                let shard = error.pointer("/failed_shards/0/reason");
                refused_definitions::told(shard.unwrap_or(error)).into()
            },
        );
        if found != *expected {
            others.push(format!("{agg}\n  {expected}\n  {found}"));
        }
    }
    delete_index_quietly(&name).await;
    none(&others);
}
