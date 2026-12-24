//! The `percolator` field as OpenSearch 3.10.1 maps, checks and shows it (ADR 0240).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/percolator/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

fn mappings() -> Value {
    json!({"mappings": {"properties": {
        "q": {"type": "percolator"}, "k": {"type": "keyword"}, "n": {"type": "integer"}, "t": {"type": "text"},
        "o": {"type": "nested", "properties": {"q": {"type": "percolator"}, "k": {"type": "keyword"}}},
    }}})
}

async fn send(index: &mut Transcript, method: &str, path: &str, body: &Value) {
    index.send(method, path, Some(&body.to_string())).await;
}

/// `value` without the fields `names` of any object in it.
fn without(value: Value, names: &[&str]) -> Value {
    match value {
        Value::Object(fields) => fields
            .into_iter()
            .filter(|(name, _)| !names.contains(&name.as_str()))
            .map(|(name, value)| (name, without(value, names)))
            .collect(),
        Value::Array(items) => items.into_iter().map(|item| without(item, names)).collect(),
        other => other,
    }
}

#[tokio::test]
async fn what_can_be_saved() {
    let mut index = Transcript::create("percolator-saved", &mappings()).await;
    for (id, query) in [
        json!({"term": {"k": "a"}}),
        json!([{"term": {"k": "a"}}]),
        json!([{"term": {"k": "a"}}, {"match_all": {}}]),
        json!([]),
        json!(null),
        json!("k:a"),
        json!(5),
        json!({}),
        json!({"foo": {}}),
        json!({"match": {"new": "a"}}),
        json!({"exists": {"field": "new"}}),
        json!({"bool": {"filter": [{"range": {"new": {"gt": 1}}}]}}),
        json!({"query_string": {"query": "new:a"}}),
        json!({"term": {"n": "x"}}),
        json!({"regexp": {"k": "a["}}),
        json!({"nested": {"path": "k", "query": {"match_all": {}}}}),
        json!({"has_child": {"type": "c", "query": {"match_all": {}}}}),
        json!({"bool": {"must": {"has_parent": {"parent_type": "p", "query": {"match_all": {}}}}}}),
        json!({"percolate": {"field": "q", "document": {"k": "a"}}}),
    ]
    .iter()
    .enumerate()
    {
        let path = format!("/{{index}}/_doc/{id}");
        send(&mut index, "PUT", &path, &json!({"q": query})).await;
    }
    // Edgewit counts them from the start of the query, OpenSearch from that of the document.
    assert_json_snapshot!(without(index.finish().await, &["line", "col"]));
}

#[tokio::test]
async fn how_it_is_mapped_and_searched() {
    let mut index = Transcript::create("percolator-mapped", &mappings()).await;
    let query = json!({"term": {"k": "a"}});
    send(
        &mut index,
        "PUT",
        "/{index}/_doc/1?refresh=true",
        &json!({"q": query}),
    )
    .await;
    index.send("GET", "/{index}/_mapping", None).await;
    index
        .send("GET", "/{index}/_field_caps?fields=q", None)
        .await;
    for param in [
        json!({"index": false}),
        json!({"doc_values": true}),
        json!({"meta": {"a": "b"}}),
        json!({"copy_to": "k"}),
        json!({"fields": {"x": {"type": "keyword"}}}),
    ] {
        let mut field = param;
        field["type"] = json!("percolator");
        let body = json!({"properties": {"other": field}});
        send(&mut index, "PUT", "/{index}/_mapping", &body).await;
    }
    for body in [
        json!({"query": {"term": {"q": "x"}}}),
        json!({"query": {"terms": {"q": ["x"]}}}),
        json!({"query": {"match": {"q": "x"}}}),
        json!({"query": {"range": {"q": {"gte": 1}}}}),
        json!({"query": {"prefix": {"q": "x"}}}),
        json!({"query": {"wildcard": {"q": "x"}}}),
        json!({"sort": ["q"]}),
        json!({"aggs": {"x": {"terms": {"field": "q"}}}}),
        json!({"docvalue_fields": ["q"]}),
    ] {
        let path = "/{index}/_search?filter_path=error.root_cause.type,error.root_cause.reason";
        send(&mut index, "POST", path, &body).await;
    }
    assert_json_snapshot!(index.finish().await);
}

/// The saved queries of objects are found by a `nested` query, and by no other.
#[tokio::test]
async fn in_nested_objects() {
    let mut index = Transcript::create("percolator-nested", &mappings()).await;
    for (id, words) in [(1, ["a", "b"]), (2, ["b", "c"]), (3, ["c", "d"])] {
        let objects = words.map(|word| json!({"q": {"term": {"k": word}}, "k": word}));
        let path = format!("/{{index}}/_doc/{id}?refresh=true");
        send(&mut index, "PUT", &path, &json!({ "o": objects })).await;
    }
    let query = json!({"percolate": {"field": "o.q", "document": {"k": "b"}}});
    let nested = |query: &Value| json!({"nested": {"path": "o", "query": query}});
    let both = |word: &str| json!({"bool": {"must": [query, {"term": {"o.k": word}}]}});
    for query in [
        query.clone(),
        nested(&query),
        nested(&both("b")),
        nested(&both("a")),
    ] {
        let path = "/{index}/_search?filter_path=hits.hits._id,hits.hits._score,hits.hits.fields";
        send(
            &mut index,
            "POST",
            path,
            &json!({"query": query, "sort": ["_doc"], "track_scores": true}),
        )
        .await;
    }
    assert_json_snapshot!(index.finish().await);
}
