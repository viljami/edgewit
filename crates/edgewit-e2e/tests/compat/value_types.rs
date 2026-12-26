//! `value_type` of an aggregation, and results that JSON has no number for, as OpenSearch 3.10.1 answers (ADR 0292).
//! <https://docs.opensearch.org/3.10/aggregations/>

use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    refused_definitions::told,
};

/// Edgewit's own tests hold its aggregations against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/aggs/tests/value_type.json");

#[tokio::test]
async fn aggregations_take_values_for_the_type_given() {
    let list: Value = serde_json::from_str(LIST).unwrap();
    let name = unique_name("value-types");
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
        let body = json!({"size": 0, "aggs": {"a": agg}}).to_string();
        let (_, answer) = call("POST", &format!("/{name}/_search"), Some(&body)).await;
        let found = answer.get("error").map_or_else(
            || answer["aggregations"]["a"].clone(),
            |error| {
                let shard = error.pointer("/failed_shards/0/reason");
                told(shard.unwrap_or(error)).into()
            },
        );
        if found != *expected {
            others.push(format!("{agg}\n  {expected}\n  {found}"));
        }
    }
    delete_index_quietly(&name).await;
    assert!(others.is_empty(), "{}", others.join("\n"));
}
