//! The field type `hll`, as OpenSearch 3.10.1 has it (ADR 0394).
//! <https://github.com/opensearch-project/OpenSearch/blob/3.10.1/server/src/main/java/org/opensearch/index/mapper/HllFieldMapper.java>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, unique_name},
    listed::aggregations_answer,
    mapped_source::answers,
};

/// Sketches of precision 4 with two hashes each, one of them in both.
const ONE: &str = "BAACAAAAAgAAAAQ=";
const OTHER: &str = "BAACAAAABAAAAAY=";
/// One hash, of precision 5.
const FINER: &str = "BQABAAAAAg==";

/// Edgewit's own tests hold it against the same list.
#[tokio::test]
async fn sketches_are_counted() {
    let list = include_str!("../../../edgewit-core/src/aggs/tests/sketches.json");
    aggregations_answer(list, "sketches").await;
}

fn hll(precision: u32) -> Value {
    json!({"type": "hll", "precision": precision})
}

fn mapped(field: &str, definition: &Value) -> Value {
    json!({"properties": {field: definition}})
}

/// The answers to `requests`, each beside its body.
async fn told(id: &str, requests: Vec<(&str, &str, Value)>) -> Vec<Value> {
    let mut found = answers(id, &requests).await;
    for (answer, (.., body)) in found.iter_mut().zip(requests) {
        answer["body"] = body;
    }
    found
}

/// The parameters of the type, and what changes of it.
#[tokio::test]
async fn sketches_are_mapped() {
    let id = unique_name("sketches");
    let mut field = hll(4);
    field["meta"] = json!({"unit": "x"});
    let mut requests = vec![("PUT", "/ID", json!({"mappings": mapped("h", &field)}))];
    for (name, value) in [
        ("precision", json!(3)),
        ("precision", json!(19)),
        ("precision", json!("12")),
        ("precision", json!("x")),
        ("precision", json!(12.7)),
        ("precision", Value::Null),
        ("precision", json!(99_999_999_999_i64)),
        ("index", json!(true)),
        ("index", json!(false)),
        ("index", json!("x")),
        ("store", json!(true)),
        ("doc_values", json!(false)),
        ("doc_values", Value::Null),
        ("null_value", json!(ONE)),
        ("ignore_malformed", json!(true)),
        ("ignore_above", json!(3)),
        ("boost", json!(2)),
        ("index_options", json!("docs")),
        ("copy_to", json!("x")),
        ("fields", json!({"k": {"type": "keyword"}})),
    ] {
        let mut field = json!({"type": "hll"});
        field[name] = value;
        requests.push(("PUT", "/ID/_mapping", mapped(name, &field)));
    }
    for field in [hll(4), json!({"type": "hll"}), json!({"type": "binary"})] {
        requests.push(("PUT", "/ID/_mapping", mapped("h", &field)));
    }
    requests.push(("GET", "/ID/_mapping", Value::Null));
    let defaults = "/ID/_mapping/field/h?include_defaults=true";
    requests.push(("GET", defaults, Value::Null));
    requests.push(("GET", "/ID/_field_caps?fields=h", Value::Null));
    let found = told(&id, requests).await;
    delete_index_quietly(&id).await;
    assert_json_snapshot!(found);
}

/// The values that are no sketch. OpenSearch's error shows nothing of a text that it has read, Edgewit's shows the text.
#[tokio::test]
async fn other_values_are_refused() {
    let id = unique_name("sketches");
    let mut requests = vec![("PUT", "/ID", json!({"mappings": mapped("h", &hll(4))}))];
    for value in [
        json!(ONE),
        json!("BAEBAQEBAQEBAQEBAQEBAQEB"),
        json!([]),
        Value::Null,
        json!([ONE, OTHER]),
        json!(FINER),
        // Of precision 2, of another kind, and with more hashes than there are.
        json!("AgABAAAAAg=="),
        json!("BAIB"),
        json!("BAD//////////38="),
    ] {
        requests.push(("PUT", "/ID/_doc/1", json!({ "h": value })));
    }
    let mut found = told(&id, requests).await;
    delete_index_quietly(&id).await;
    for answer in &mut found {
        if let Some(error) = answer.pointer_mut("/answer/error/caused_by") {
            answer["answer"] = error.take();
        }
    }
    assert_json_snapshot!(found);
}

/// Nothing but `exists` finds a sketch, and nothing sorts or shows it.
#[tokio::test]
async fn sketches_are_not_searched() {
    let id = unique_name("sketches");
    let mut requests = vec![
        (
            "PUT",
            "/ID",
            json!({"settings": {"number_of_shards": 1}, "mappings": mapped("h", &hll(4))}),
        ),
        ("PUT", "/ID/_doc/1", json!({ "h": ONE })),
        ("PUT", "/ID/_doc/2?refresh=true", json!({"a": 1})),
    ];
    for query in [
        json!({"exists": {"field": "h"}}),
        json!({"term": {"h": "a"}}),
        json!({"terms": {"h": ["a"]}}),
        json!({"match": {"h": "a"}}),
        json!({"range": {"h": {"gte": 1}}}),
        json!({"prefix": {"h": "a"}}),
        json!({"wildcard": {"h": "a*"}}),
        json!({"regexp": {"h": "a"}}),
        json!({"fuzzy": {"h": "a"}}),
        json!({"match_phrase_prefix": {"h": "a b"}}),
        json!({"match_bool_prefix": {"h": "a"}}),
        json!({"multi_match": {"query": "a", "fields": ["h"]}}),
        json!({"query_string": {"query": "BAACAAAAAgAAAAQ"}}),
        json!({"simple_query_string": {"query": "a", "fields": ["h"]}}),
        json!({"more_like_this": {"fields": ["h"], "like": "a"}}),
        json!({"rank_feature": {"field": "h"}}),
    ] {
        requests.push((
            "POST",
            "/ID/_search",
            json!({"query": query, "_source": false}),
        ));
    }
    for body in [
        json!({"sort": ["h"]}),
        json!({"docvalue_fields": ["h"]}),
        json!({"stored_fields": ["h"]}),
        json!({"collapse": {"field": "h"}}),
    ] {
        requests.push(("POST", "/ID/_search", body));
    }
    let found = told(&id, requests).await;
    delete_index_quietly(&id).await;
    assert_json_snapshot!(found);
}

/// Several indices are counted together when their sketches have one precision; that of values follows from the
/// `precision_threshold`.
#[tokio::test]
async fn sketches_of_several_indices_merge() {
    let id = unique_name("sketches");
    let keyword = json!({"type": "keyword"});
    let mut requests = Vec::new();
    for (index, field, value) in [
        ("/ID-a", &hll(4), ONE),
        ("/ID-b", &hll(4), OTHER),
        ("/ID-c", &hll(5), FINER),
        ("/ID-d", &keyword, "x"),
        ("/ID-e", &hll(5), ""),
    ] {
        requests.push(("PUT", index, json!({"mappings": mapped("h", field)})));
        let document = match index {
            "/ID-a" => "/ID-a/_doc/1?refresh=true",
            "/ID-b" => "/ID-b/_doc/1?refresh=true",
            "/ID-c" => "/ID-c/_doc/1?refresh=true",
            "/ID-d" => "/ID-d/_doc/1?refresh=true",
            _ => continue,
        };
        requests.push(("PUT", document, json!({ "h": value })));
    }
    for (path, threshold) in [
        ("/ID-a,ID-b/_search", 3000),
        ("/ID-a,ID-c/_search", 3000),
        ("/ID-a,ID-d/_search", 3000),
        ("/ID-a,ID-d/_search", 1),
        ("/ID-a,ID-e/_search", 3000),
    ] {
        let count = json!({"cardinality": {"field": "h", "precision_threshold": threshold}});
        requests.push(("POST", path, json!({"size": 0, "aggs": {"x": count}})));
    }
    let found = told(&id, requests).await;
    for index in ["a", "b", "c", "d", "e"] {
        delete_index_quietly(&format!("{id}-{index}")).await;
    }
    assert_json_snapshot!(found);
}
