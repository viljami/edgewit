//! `quote_field_suffix` of `query_string` and `simple_query_string`, as OpenSearch 3.10.1 searches with it.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/query-string/>

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Edgewit's own tests hold its searches against the same list.
const LIST: &str = include_str!("../../../edgewit-core/src/search/tests/quoted.json");

#[tokio::test]
async fn phrases_are_searched_in_the_fields_of_the_ending() {
    let list: Value = serde_json::from_str(LIST).unwrap();
    let name = unique_name("quoted");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": list["mappings"]});
    put_index(&name, Some(&body)).await;
    for (id, document) in list["documents"].as_array().unwrap().iter().enumerate() {
        let path = format!("/{name}/_doc/{id}");
        call("PUT", &path, Some(&document.to_string())).await;
    }
    ok("POST", &format!("/{name}/_refresh"), None).await;

    let mut others = Vec::new();
    for case in list["queries"].as_array().unwrap() {
        let expected: BTreeMap<String, f64> = serde_json::from_value(case[1].clone()).unwrap();
        let body = json!({ "query": case[0] }).to_string();
        let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
        let found: BTreeMap<String, f64> = answer["hits"]["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| {
                let id = hit["_id"].as_str().unwrap().to_owned();
                (id, hit["_score"].as_f64().unwrap())
            })
            .collect();
        let are_close = found.len() == expected.len()
            && found
                .iter()
                .zip(&expected)
                .all(|((id, score), (other, expected))| {
                    id == other && (score - expected).abs() < 0.001
                });
        if !are_close {
            others.push(format!("{}\n  {expected:?}\n  {found:?}", case[0]));
        }
    }
    delete_index_quietly(&name).await;
    assert!(others.is_empty(), "{}", others.join("\n"));
}
