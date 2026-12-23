//! `flat_object` fields, whose values are found by the field and by their own path, as OpenSearch 3.10.1 answers them
//! (ADR 0198). <https://docs.opensearch.org/3.10/field-types/supported-field-types/flat-object/>
//!
//! What OpenSearch gets wrong is in the tests of `edgewit-core`: sorting and grouping by a path (it answers
//! `java.lang.Object@…`), patterns with an `|`, and a key with an `=`.

use insta::{assert_json_snapshot, with_settings};
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const TYPE: &str = "flat_object";

async fn index() -> String {
    let name = unique_name("flat-object");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "f": {"type": TYPE},
        "n": {"type": TYPE, "index": false},
        "o": {"properties": {"f": {"type": TYPE}}},
        "k": {"type": "keyword"},
        "whole": {"type": "alias", "path": "f"},
    }}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut lines = String::new();
    for (id, value) in [
        json!({"a": "x", "b": {"c": "y", "d": [1, 2]}}),
        json!({"a": "xy", "b.c": "z", "e": true}),
        json!({"a": ["x", "q"], "b": [{"c": "y"}, {"c": "w"}]}),
        json!({}),
        json!({"a": null}),
        json!(null),
        json!({"a": {"b": {}}}),
        json!({"n": 1.5, "s": "Hello World", "t": ""}),
        json!({"a b": "x", "c": {"d.e": "y"}}),
        json!([{"a": "x"}, {"a": "y"}, null]),
        json!([]),
    ]
    .iter()
    .enumerate()
    {
        let action = json!({"index": {"_id": format!("{id:02}")}});
        let source = json!({"f": value, "n": value, "o": {"f": value}});
        lines.push_str(&[action.to_string(), source.to_string(), String::new()].join("\n"));
    }
    let written = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    assert_eq!(written["errors"], false, "{written}");
    name
}

/// The ids, scores and fields of the hits of `body` by id, or its error.
async fn search(index: &str, body: &Value) -> Value {
    let path = format!("/{index}/_search?_source=false&size=20");
    let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
    let Some(hits) = answer["hits"]["hits"].as_array() else {
        let cause = &answer["error"]["root_cause"][0];
        return json!([cause["type"], cause["reason"]]);
    };
    let mut shown: Vec<(String, Value)> = hits
        .iter()
        .map(|hit| {
            let id = hit["_id"].as_str().unwrap_or_default().to_owned();
            let line = match hit.get("fields") {
                Some(fields) => json!([hit["_score"], fields]),
                None => hit["_score"].clone(),
            };
            (id, line)
        })
        .collect();
    shown.sort_by(|a, b| a.0.cmp(&b.0));
    Value::Object(shown.into_iter().collect())
}

#[rstest]
#[case::whole("f")]
#[case::path("f.a")]
#[case::deep_path("f.b.c")]
#[case::object("f.b")]
#[case::numbers("f.b.d")]
#[case::unknown("f.nope")]
#[case::space("f.a b")]
#[case::not_indexed("n")]
#[case::not_indexed_path("n.a")]
#[case::in_an_object("o.f.a")]
#[case::alias("whole")]
#[case::path_of_an_alias("whole.a")]
#[tokio::test]
async fn queries_find_values(#[case] field: &str) {
    let name = index().await;
    let mut shown = Vec::new();
    for query in [
        json!({"term": {field: "x"}}),
        json!({"term": {field: {"value": "X", "case_insensitive": true}}}),
        json!({"term": {field: {"value": "x", "boost": 3}}}),
        json!({"term": {field: 1}}),
        json!({"term": {field: true}}),
        json!({"term": {field: ""}}),
        json!({"terms": {field: ["x", "y"]}}),
        json!({"match": {field: "x"}}),
        json!({"match": {field: "hello world"}}),
        json!({"match": {field: "Hello World"}}),
        json!({"match_phrase": {field: "x"}}),
        json!({"prefix": {field: "x"}}),
        json!({"prefix": {field: {"value": "X", "case_insensitive": true}}}),
        json!({"wildcard": {field: "*x*"}}),
        json!({"wildcard": {field: "?"}}),
        json!({"regexp": {field: "x.?"}}),
        json!({"range": {field: {"gte": "x", "lt": "z"}}}),
        json!({"range": {field: {"gt": "x"}}}),
        json!({"range": {field: {"lte": "x"}}}),
        json!({"range": {field: {}}}),
        json!({"exists": {"field": field}}),
        json!({"query_string": {"query": "x", "fields": [field]}}),
        json!({"query_string": {"query": "x*", "fields": [field]}}),
        json!({"query_string": {"query": "x y", "fields": [field]}}),
        json!({"simple_query_string": {"query": "x | y", "fields": [field]}}),
        json!({"multi_match": {"query": "x", "fields": [field, "k"]}}),
        json!({"bool": {"must_not": [{"term": {field: "x"}}], "filter": [{"exists": {"field": field}}]}}),
    ] {
        let found = search(&name, &json!({ "query": query })).await;
        shown.push(json!([query, found]));
    }
    with_settings!({snapshot_suffix => field.replace(['.', ' '], "-")}, {
        assert_json_snapshot!("queries_find_values", shown);
    });
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn every_field_includes_the_whole_object() {
    let name = index().await;
    let mut shown = Vec::new();
    for query in [
        json!({"query_string": {"query": "x"}}),
        json!({"multi_match": {"query": "x", "fields": ["*"]}}),
        json!({"multi_match": {"query": "x", "fields": ["f.a*"]}}),
        json!({"match_phrase_prefix": {"f": "x"}}),
        json!({"match_phrase_prefix": {"f.a": "x"}}),
    ] {
        let found = search(&name, &json!({ "query": query })).await;
        shown.push(json!([query, found]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn only_a_path_has_doc_values() {
    let name = index().await;
    let mut shown = Vec::new();
    for body in [
        json!({"docvalue_fields": ["f.a", "f.b.c", "f.b", "f.b.d", "f.e", "whole.a"]}),
        json!({"docvalue_fields": ["f"]}),
        json!({"docvalue_fields": ["f*"]}),
        json!({"fields": [{"field": "f", "format": "x"}]}),
        json!({"fields": [{"field": "f.a", "format": "x"}]}),
        json!({"fields": ["f.a*"]}),
        json!({"sort": ["f"]}),
        json!({"size": 0, "aggs": {"x": {"terms": {"field": "f"}}}}),
        json!({"size": 0, "aggs": {"x": {"cardinality": {"field": "n"}}}}),
        json!({"size": 0, "aggs": {"x": {"max": {"field": "f"}}}}),
    ] {
        let found = search(&name, &body).await;
        shown.push(json!([body, found]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn fields_show_a_whole_object_as_text() {
    let name = unique_name("flat-object");
    let mappings = json!({"mappings": {"properties": {"f": {"type": TYPE}}}});
    put_index(&name, Some(&mappings)).await;
    let mut shown = Vec::new();
    for value in [
        json!({"a": "x", "b": {"c": [1, null, {"d": true}]}}),
        json!([{"a": "x"}, {"a": 1.5}, null]),
        json!({}),
        json!([]),
        json!(null),
    ] {
        let path = format!("/{name}/_doc/1?refresh=true");
        call("PUT", &path, Some(&json!({ "f": value }).to_string())).await;
        let found = search(&name, &json!({"fields": ["f"]})).await;
        shown.push(json!([value, found]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn mappings_have_only_index() {
    let mut shown = Vec::new();
    for params in [
        json!({}),
        json!({"index": true}),
        json!({"index": "false"}),
        json!({"doc_values": false}),
        json!({"ignore_above": 3, "index": false}),
        json!({"fields": {"k": {"type": "keyword"}}}),
        json!({"properties": {"a": {"type": "keyword"}}}),
        json!({"depth_limit": 2}),
        json!({"dynamic": false}),
    ] {
        let name = unique_name("flat-object");
        let mut field = json!({ "type": TYPE });
        if let (Some(field), Some(params)) = (field.as_object_mut(), params.as_object()) {
            field.extend(params.clone());
        }
        let body = json!({"mappings": {"properties": {"f": field}}}).to_string();
        let (status, answer) = call("PUT", &format!("/{name}"), Some(&body)).await;
        shown.push(if status == StatusCode::OK {
            let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
            json!([params, mapping[&name]["mappings"]])
        } else {
            json!([params, answer["error"]["reason"]])
        });
        delete_index_quietly(&name).await;
    }
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn updates_keep_the_type() {
    let name = index().await;
    let mut shown = Vec::new();
    for properties in [
        json!({"f": {"type": TYPE}}),
        json!({"n": {"type": TYPE, "index": false}}),
        json!({"f": {"type": TYPE, "index": false}}),
        json!({"n": {"type": TYPE}}),
        json!({"f": {"type": "keyword"}}),
        json!({"k": {"type": TYPE}}),
        json!({"f": {"properties": {"a": {"type": "keyword"}}}}),
        json!({"f.a": {"type": "keyword"}}),
        json!({"o": {"type": TYPE}}),
    ] {
        let body = json!({ "properties": properties }).to_string();
        let (_, answer) = call("PUT", &format!("/{name}/_mapping"), Some(&body)).await;
        let error = &answer["error"];
        shown.push(json!([
            properties,
            answer["acknowledged"],
            error["type"],
            error["reason"]
        ]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn documents_give_objects() {
    let name = index().await;
    let mut shown = Vec::new();
    for source in [
        json!({"f": "x"}),
        json!({"f": 5}),
        json!({"f": true}),
        json!({"f": ["x"]}),
        json!({"f": [{"a": "x"}, 5]}),
        json!({"f": null}),
        json!({"f.a": "x"}),
        json!({"f": {"a": "x"}, "f.b": "y"}),
        json!({"o.f": {"a": "x"}}),
        json!({"o.f.a": "x"}),
        json!({"whole": {"a": "x"}}),
    ] {
        let path = format!("/{name}/_doc/1?refresh=true");
        let (_, answer) = call("PUT", &path, Some(&source.to_string())).await;
        let error = &answer["error"];
        shown.push(json!([
            source,
            answer["result"],
            error["type"],
            error["reason"],
            error["caused_by"]["type"],
            error["caused_by"]["reason"],
            error["root_cause"][0]["type"],
        ]));
    }
    // No key became a field.
    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
    shown.push(mapping[&name]["mappings"]["properties"].clone());
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn a_malformed_value_is_left_out_when_the_index_says_so() {
    let name = unique_name("flat-object");
    let body = json!({
        "settings": {"index.mapping.ignore_malformed": true},
        "mappings": {"properties": {"f": {"type": TYPE}}},
    });
    put_index(&name, Some(&body)).await;
    let mut shown = Vec::new();
    for value in [json!("x"), json!([{"a": "p"}, 5]), json!({"a": "p"})] {
        let path = format!("/{name}/_doc/1?refresh=true");
        call("PUT", &path, Some(&json!({ "f": value }).to_string())).await;
        let body = json!({"query": {"term": {"f": "p"}}, "fields": ["f", "_ignored"]});
        shown.push(json!([value, search(&name, &body).await]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn templates_map_new_fields_and_nested_objects_hold_them() {
    let name = unique_name("flat-object");
    let body = json!({"mappings": {
        "dynamic_templates": [{"labels": {"match": "label*", "mapping": {"type": TYPE}}}],
        "properties": {"n": {"type": "nested", "properties": {"f": {"type": TYPE}}}},
    }});
    put_index(&name, Some(&body)).await;
    let source = json!({"labels": {"a": {"b": "x"}}, "n": [{"f": {"a": "x"}}, {"f": {"a": "y"}}]});
    let path = format!("/{name}/_doc/1?refresh=true");
    call("PUT", &path, Some(&source.to_string())).await;
    let update = json!({"doc": {"labels": {"c": "new"}}}).to_string();
    ok(
        "POST",
        &format!("/{name}/_update/1?refresh=true"),
        Some(&update),
    )
    .await;

    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
    let mut shown = vec![mapping[&name]["mappings"]["properties"].clone()];
    for query in [
        json!({"term": {"labels.a.b": "x"}}),
        json!({"term": {"labels.c": "new"}}),
        json!({"nested": {"path": "n", "query": {"term": {"n.f.a": "y"}},
            "inner_hits": {"docvalue_fields": ["n.f.a"]}}}),
    ] {
        let body = json!({ "query": query }).to_string();
        let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
        let hit = &answer["hits"]["hits"][0];
        let inner = &hit["inner_hits"]["n"]["hits"]["hits"][0]["fields"];
        shown.push(json!([query, hit["_id"], inner]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn field_caps_name_a_path_only_when_asked() {
    let name = index().await;
    let mut shown = Vec::new();
    for fields in ["f", "f.a", "f*", "n", "n.a", "whole", "whole.a"] {
        let path = format!("/{name}/_field_caps?fields={fields}");
        shown.push(json!([fields, ok("GET", &path, None).await["fields"]]));
    }
    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}
