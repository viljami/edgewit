//! `token_count` and `constant_keyword` as OpenSearch 3.10.1 answers them (ADR 0226).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/token-count/>
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/constant-keyword/>
//!
//! OpenSearch sorts and counts a `constant_keyword` by the name of the index, shows its value as a list in a list, and
//! refuses `fuzzy` and `collapse` on it: what Edgewit does there is in the tests of `edgewit-core`.

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// What the mapping of a field is shown as, or its error with the cause.
async fn mapped(field: &Value) -> Value {
    let name = unique_name("small-types");
    let body = json!({"mappings": {"properties": {"f": field}}}).to_string();
    let (status, answer) = call("PUT", &format!("/{name}"), Some(&body)).await;
    if status != StatusCode::OK {
        return refusal(&answer);
    }
    let shown = ok("GET", &format!("/{name}/_mapping"), None).await;
    delete_index_quietly(&name).await;
    shown[&name]["mappings"]["properties"]["f"].clone()
}

fn refusal(answer: &Value) -> Value {
    let error = &answer["error"];
    json!([
        error["type"],
        error["reason"],
        error["root_cause"][0]["type"]
    ])
}

/// An index with a `token_count` of each kind and constants, and what it said to each of `documents`.
async fn index(documents: &[Value]) -> (String, Vec<Value>) {
    let name = unique_name("small-types");
    let body = json!({
        "settings": {
            "number_of_shards": 1,
            "analysis": {"analyzer": {"stop": {"type": "standard", "stopwords": ["the", "dog"]}}},
        },
        "mappings": {"properties": {
            "a": {"type": "token_count", "analyzer": "stop"},
            "b": {"type": "token_count", "analyzer": "stop", "enable_position_increments": false},
            "z": {"type": "token_count", "analyzer": "standard", "null_value": -3},
            "k": {"type": "keyword", "fields": {"n": {"type": "token_count", "analyzer": "english"}}},
            "x": {"type": "token_count", "analyzer": "standard", "index": false},
            "c": {"type": "constant_keyword", "value": "Prod Env"},
            "o": {"properties": {"c": {"type": "constant_keyword", "value": "x"}}},
            "t": {"type": "text", "fields": {"c": {"type": "constant_keyword", "value": "q"}}},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut said = Vec::new();
    for (id, document) in documents.iter().enumerate() {
        let path = format!("/{name}/_doc/{id:02}?refresh=true");
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        let shown = if status.is_success() {
            answer["result"].clone()
        } else {
            refusal(&answer)
        };
        said.push(json!([document, shown]));
    }
    (name, said)
}

fn documents() -> Vec<Value> {
    vec![
        json!({"a": "the quick the fox the dog", "b": "the quick the fox the dog", "z": "", "k": "Running foxes are here", "x": "a b"}),
        json!({"a": 7, "b": true, "z": null, "c": "Prod Env"}),
        json!({"a": ["one two", "three the"], "z": [null, "q"], "c": ["Prod Env", "Prod Env"]}),
        json!({"a": "", "c": [], "t": "q"}),
        json!({"a": null}),
    ]
}

async fn hits(index: &str, body: &Value) -> Value {
    let path = format!("/{index}/_search?_source=false&size=20");
    let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
    if status != StatusCode::OK {
        return json!(answer["error"]["root_cause"][0]["reason"]);
    }
    let shown = answer["hits"]["hits"].as_array().unwrap().iter();
    shown
        .map(|hit| json!([hit["_id"], hit["_score"], hit["sort"], hit["fields"]]))
        .collect()
}

#[tokio::test]
async fn parameters() {
    let count = |more: Value| {
        let mut field = json!({"type": "token_count", "analyzer": "standard"});
        let more = more.as_object().unwrap().clone();
        field.as_object_mut().unwrap().extend(more);
        field
    };
    let constant = |more: Value| {
        let mut field = json!({"type": "constant_keyword", "value": "a"});
        let more = more.as_object().unwrap().clone();
        field.as_object_mut().unwrap().extend(more);
        field
    };
    let mut shown = Vec::new();
    for field in [
        count(json!({})),
        count(json!({"null_value": 1.5})),
        count(json!({"null_value": "3"})),
        count(json!({"null_value": "x"})),
        count(json!({"null_value": null})),
        count(json!({"index": false})),
        count(json!({"doc_values": false})),
        count(json!({"store": true})),
        count(json!({"meta": {"a": "b"}})),
        count(json!({"copy_to": "g"})),
        count(json!({"boost": 2})),
        count(json!({"similarity": "BM25"})),
        count(json!({"coerce": true})),
        count(json!({"ignore_malformed": true})),
        count(json!({"ignore_above": 3})),
        count(json!({"search_analyzer": "simple"})),
        count(json!({"enable_position_increments": true})),
        count(json!({"enable_position_increments": "false"})),
        count(json!({"enable_position_increments": "x"})),
        count(json!({"fields": {"k": {"type": "keyword"}}})),
        count(json!({"analyzer": null})),
        count(json!({"analyzer": 5})),
        json!({"type": "token_count"}),
        constant(json!({})),
        constant(json!({"value": ""})),
        constant(json!({"value": 5})),
        constant(json!({"value": null})),
        constant(json!({"value": ["a"]})),
        constant(json!({"meta": {"a": "b"}})),
        constant(json!({"copy_to": "g"})),
        constant(json!({"index": false})),
        constant(json!({"fields": {"k": {"type": "keyword"}}})),
        json!({"type": "constant_keyword"}),
    ] {
        shown.push(json!([field, mapped(&field).await]));
    }
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn documents_that_fit_and_do_not() {
    let mut all = documents();
    all.extend([
        json!({"a": {"x": 1}}),
        json!({"a": [1.5, {"b": 2}]}),
        json!({"c": "prod env"}),
        json!({"c": 5}),
        json!({"c": null}),
        json!({"c": ""}),
        json!({"c": ["Prod Env", "z"]}),
        json!({"c": {"a": 1}}),
        json!({"o": {"c": "y"}}),
        json!({"t": "other"}),
    ]);
    let (name, said) = index(&all).await;
    assert_json_snapshot!(said);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn queries_for_counts() {
    let (name, _) = index(&documents()).await;
    let mut shown = Vec::new();
    for query in [
        json!({"term": {"a": 6}}),
        json!({"term": {"a": {"value": 2, "boost": 3}}}),
        json!({"term": {"a": 2.5}}),
        json!({"terms": {"a": [0, 1]}}),
        json!({"match": {"a": 2}}),
        json!({"match": {"a": "two words"}}),
        json!({"range": {"a": {"gte": 1}}}),
        json!({"range": {"b": {"gte": 0}}}),
        json!({"range": {"z": {"gte": -5, "lt": 1}}}),
        json!({"range": {"k.n": {"gte": 1}}}),
        json!({"term": {"x": 2}}),
        json!({"exists": {"field": "a"}}),
        json!({"query_string": {"query": "a:>1"}}),
        json!({"prefix": {"a": "2"}}),
        json!({"fuzzy": {"a": 2}}),
    ] {
        shown.push(json!([query, hits(&name, &json!({"query": query})).await]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn queries_for_constants() {
    let (name, _) = index(&documents()).await;
    let mut shown = Vec::new();
    for query in [
        json!({"term": {"c": "Prod Env"}}),
        json!({"term": {"c": "prod env"}}),
        json!({"term": {"c": {"value": "prod env", "case_insensitive": true}}}),
        json!({"term": {"c": {"value": "Prod Env", "boost": 3}}}),
        json!({"terms": {"c": ["a", "Prod Env"]}}),
        json!({"terms": {"c": ["a"]}}),
        json!({"match": {"c": "prod"}}),
        json!({"match": {"c": "Prod Env"}}),
        json!({"match_phrase": {"c": "Prod Env"}}),
        json!({"prefix": {"c": "Pro"}}),
        json!({"prefix": {"c": "pro"}}),
        json!({"prefix": {"c": {"value": "pro", "case_insensitive": true}}}),
        json!({"wildcard": {"c": "*Env"}}),
        json!({"wildcard": {"c": "*env"}}),
        json!({"regexp": {"c": "Prod.*"}}),
        json!({"regexp": {"c": "Prod"}}),
        json!({"range": {"c": {"gte": "A"}}}),
        json!({"range": {"c": {"gt": "Prod Env"}}}),
        json!({"exists": {"field": "c"}}),
        json!({"exists": {"field": "o"}}),
        json!({"term": {"o.c": "x"}}),
        json!({"term": {"t.c": "q"}}),
        json!({"query_string": {"query": "c:Prod*"}}),
        json!({"simple_query_string": {"query": "\"Prod Env\"", "fields": ["c"]}}),
        json!({"bool": {"must_not": {"term": {"c": "z"}}}}),
    ] {
        shown.push(json!([query, hits(&name, &json!({"query": query})).await]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn counts_sort_show_and_add_up() {
    let (name, _) = index(&documents()).await;
    let mut shown = Vec::new();
    for field in ["a", "b", "z", "k.n", "x"] {
        let sort = json!({"sort": [{field: "desc"}, {"_doc": "asc"}]});
        let fields = json!({"docvalue_fields": [field], "sort": ["_doc"]});
        let given = json!({"fields": [field], "sort": ["_doc"]});
        let body =
            json!({"aggs": {"t": {"terms": {"field": field}}, "s": {"stats": {"field": field}}}});
        let path = format!("/{name}/_search?size=0");
        let aggs = ok("POST", &path, Some(&body.to_string())).await;
        shown.push(json!({
            "field": field, "sorted": hits(&name, &sort).await, "docvalue_fields": hits(&name, &fields).await,
            "fields": hits(&name, &given).await, "aggregations": aggs["aggregations"],
        }));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[rstest]
#[tokio::test]
async fn updates_of_the_mapping() {
    let (name, _) = index(&[]).await;
    let mut shown = Vec::new();
    for fields in [
        json!({"a": {"type": "integer"}}),
        json!({"a": {"type": "token_count"}}),
        json!({"a": {"type": "token_count", "analyzer": "nope"}}),
        json!({"a": {"type": "token_count", "analyzer": "stop", "enable_position_increments": false}}),
        json!({"a": {"type": "token_count", "analyzer": "stop", "null_value": 4}}),
        json!({"z": {"type": "token_count", "analyzer": "standard"}}),
        json!({"a": {"type": "token_count", "analyzer": "stop", "index": false}}),
        json!({"a": {"type": "token_count", "analyzer": "stop", "store": true}}),
        json!({"a": {"type": "token_count", "analyzer": "standard"}}),
        json!({"c": {"type": "constant_keyword"}}),
        json!({"c": {"type": "constant_keyword", "value": "z"}}),
        json!({"c": {"type": "keyword"}}),
        json!({"k": {"type": "constant_keyword", "value": "z"}}),
        json!({"c": {"type": "constant_keyword", "value": "Prod Env"}}),
        json!({"new": {"type": "constant_keyword", "value": "later"}}),
    ] {
        let body = json!({"properties": fields}).to_string();
        let (status, answer) = call("PUT", &format!("/{name}/_mapping"), Some(&body)).await;
        let said = if status == StatusCode::OK {
            json!("ok")
        } else {
            refusal(&answer)
        };
        shown.push(json!([fields, said]));
    }
    let after = ok("GET", &format!("/{name}/_mapping"), None).await;
    let caps = ok(
        "GET",
        &format!("/{name}/_field_caps?fields=a,z,k.n,c,new"),
        None,
    )
    .await;
    assert_json_snapshot!(json!([shown, after[&name]["mappings"], caps["fields"]]));
    delete_index_quietly(&name).await;
}
