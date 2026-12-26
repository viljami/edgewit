//! Saved queries on fields that the index does not have, which `index.percolator.map_unmapped_fields_as_text` takes for
//! `text`, as OpenSearch 3.10.1 saves and matches them (ADR 0291).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/percolator/>

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    refused_definitions::told,
};

/// Edgewit's own tests hold its searches against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/search/tests/saved_as_text.json");

/// Saves `queries` by their names, and returns the errors other than those expected.
async fn save(index: &str, queries: &Value) -> Vec<String> {
    let queries: BTreeMap<String, (Value, String)> =
        serde_json::from_value(queries.clone()).unwrap();
    let mut others = Vec::new();
    for (name, (query, expected)) in queries {
        let path = format!("/{index}/_doc/{}", name.replace(' ', "_"));
        let body = json!({ "q": query }).to_string();
        let (_, answer) = call("PUT", &path, Some(&body)).await;
        let said = answer.get("error").map(told).unwrap_or_default();
        if said != expected {
            others.push(format!("{query}\n  {expected}\n  {said}"));
        }
    }
    others
}

/// The queries that match `document`, and their scores.
async fn matched(index: &str, document: &Value) -> BTreeMap<String, f64> {
    let query = json!({"percolate": {"field": "q", "document": document}});
    let body = json!({"size": 100, "query": query}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    let hits = answer["hits"]["hits"].as_array().unwrap().iter();
    let hits = hits.map(|hit| {
        let id = hit["_id"].as_str().unwrap().replace('_', " ");
        (id, hit["_score"].as_f64().unwrap())
    });
    hits.collect()
}

fn are_close(one: &BTreeMap<String, f64>, other: &BTreeMap<String, f64>) -> bool {
    let mut pairs = one.iter().zip(other);
    one.len() == other.len()
        && pairs.all(|((id, one), (other_id, other))| id == other_id && (one - other).abs() < 0.001)
}

#[tokio::test]
async fn saved_queries_may_name_other_fields() {
    let groups: Vec<Value> = serde_json::from_str(LIST).unwrap();
    let mut others = Vec::new();
    for group in groups {
        let name = unique_name("percolate-as-text");
        let mut settings = group["settings"].clone();
        settings["number_of_shards"] = 1.into();
        let body = json!({"settings": settings, "mappings": group["mappings"]});
        put_index(&name, Some(&body)).await;
        others.extend(save(&name, &group["queries"]).await);
        ok("POST", &format!("/{name}/_refresh"), None).await;
        let documents: Vec<(Value, BTreeMap<String, f64>)> =
            serde_json::from_value(group["documents"].clone()).unwrap();
        for (document, expected) in documents {
            let found = matched(&name, &document).await;
            if !are_close(&found, &expected) {
                others.push(format!("{document}\n  {expected:?}\n  {found:?}"));
            }
        }
        delete_index_quietly(&name).await;
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// The setting is fixed when the index is created.
#[tokio::test]
async fn the_setting_does_not_change() {
    let name = unique_name("percolate-as-text");
    put_index(&name, None).await;
    let path = format!("/{name}/_settings");
    let body = json!({"index.percolator.map_unmapped_fields_as_text": true}).to_string();

    let (status, answer) = call("PUT", &path, Some(&body)).await;
    let defaults = ok("GET", &format!("{path}?include_defaults=true"), None).await;
    delete_index_quietly(&name).await;

    assert_eq!(status, 400, "{answer}");
    let said = told(&answer["error"]);
    let said = said.split(name.as_str()).next().unwrap();
    insta::assert_snapshot!("the_setting_does_not_change", said);
    let default = &defaults[&name]["defaults"]["index"]["percolator"];
    assert_eq!(*default, json!({"map_unmapped_fields_as_text": "false"}));
}
