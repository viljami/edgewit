//! `percolate` as OpenSearch 3.10.1 answers it (ADR 0238): the saved queries that match a document, their scores, the
//! documents that each matches and the words it marks.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/percolate/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
};

/// Queries of most kinds, saved by their names.
fn saved() -> Vec<(&'static str, Value)> {
    vec![
        ("match", json!({"match": {"t": "fox tree"}})),
        ("term", json!({"term": {"k": "a"}})),
        ("terms", json!({"terms": {"n": [1, 2, 3]}})),
        ("range", json!({"range": {"n": {"gte": 10}}})),
        (
            "bool",
            json!({"bool": {"must": [{"match": {"t": "fox"}}], "filter": [{"term": {"k": "a"}}], "must_not": [{"term": {"n": 9}}]}}),
        ),
        (
            "least",
            json!({"bool": {"should": [{"term": {"k": "a"}}, {"match": {"t": "tree"}}, {"term": {"n": 12}}], "minimum_should_match": 2}}),
        ),
        ("all", json!({"match_all": {}})),
        ("none", json!({"match_none": {}})),
        ("phrase", json!({"match_phrase": {"t": "quick fox"}})),
        ("exists", json!({"exists": {"field": "n"}})),
        ("wildcard", json!({"wildcard": {"k": "*b*"}})),
        (
            "without",
            json!({"bool": {"must_not": [{"term": {"k": "a"}}]}}),
        ),
        (
            "constant",
            json!({"constant_score": {"filter": {"term": {"k": "a"}}, "boost": 4}}),
        ),
        (
            "function",
            json!({"function_score": {"query": {"term": {"k": "a"}}, "field_value_factor": {"field": "n"}}}),
        ),
        (
            "best",
            json!({"dis_max": {"queries": [{"term": {"k": "a"}}, {"match": {"t": "tree"}}]}}),
        ),
        ("words", json!({"query_string": {"query": "t:fox OR k:b"}})),
        ("date", json!({"range": {"d": {"gte": "now-1d"}}})),
        (
            "near",
            json!({"geo_distance": {"distance": "10km", "g": [24.9, 60.1]}}),
        ),
        (
            "nested",
            json!({"nested": {"path": "o", "query": {"bool": {"must": [{"term": {"o.k": "x"}}, {"term": {"o.n": 5}}]}}}}),
        ),
        ("alias", json!({"term": {"other": "a"}})),
    ]
}

async fn put(path: &str, body: &Value) {
    let (status, answer) = call("PUT", path, Some(&body.to_string())).await;
    assert!(status == 200 || status == 201, "{path}: {answer}");
}

/// An index with [`saved`], and the document `doc` of the last test.
async fn index() -> String {
    let name = unique_name("percolate");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "q": {"type": "percolator"}, "t": {"type": "text"}, "k": {"type": "keyword"}, "n": {"type": "integer"},
            "d": {"type": "date"}, "g": {"type": "geo_point"}, "other": {"type": "alias", "path": "k"},
            "o": {"type": "nested", "properties": {"k": {"type": "keyword"}, "n": {"type": "integer"}}},
        }},
    });
    put(&format!("/{name}"), &body).await;
    for (id, query) in saved() {
        put(
            &format!("/{name}/_doc/{id}"),
            &json!({"q": query, "tag": id}),
        )
        .await;
    }
    put(&format!("/{name}/_doc/doc"), &quick()).await;
    ok("POST", &format!("/{name}/_refresh"), None).await;
    name
}

fn quick() -> Value {
    json!({"t": "the quick fox", "k": "a", "n": 3})
}

fn tree() -> Value {
    json!({"t": "a bonsai tree tree", "k": "b", "n": 12})
}

fn percolate(more: &Value) -> Value {
    let mut query = json!({"field": "q"});
    for (name, value) in more.as_object().unwrap() {
        query[name] = value.clone();
    }
    json!({ "percolate": query })
}

/// The id, score, slots and marked words of each hit of `body`, in the order of their ids, or the error.
async fn hits(index: &str, mut body: Value) -> Value {
    body["size"] = json!(50);
    let answer = call(
        "POST",
        &format!("/{index}/_search"),
        Some(&body.to_string()),
    )
    .await;
    let (status, answer) = answer;
    if status != 200 {
        let root = &answer["error"]["root_cause"][0];
        let reason = root["reason"].as_str().unwrap_or_default();
        return json!([
            status.as_u16(),
            root["type"],
            reason.replace(index, "{index}")
        ]);
    }
    let mut found: Vec<Value> = answer["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| {
            let shown = [
                &hit["_id"],
                &hit["_score"],
                &hit["fields"],
                &hit["highlight"],
            ];
            let shown = shown.into_iter().filter(|part| !part.is_null());
            shown.cloned().collect()
        })
        .collect();
    found.sort_by_key(|hit| hit[0].to_string());
    json!(found)
}

async fn all(index: &str, bodies: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let mut answers = Vec::new();
    for body in bodies {
        answers.push(json!([body, hits(index, body.clone()).await]));
    }
    answers
}

#[tokio::test]
async fn finds_the_saved_queries_that_match() {
    let name = index().await;
    let objects = json!({"o": [{"k": "x", "n": 5}, {"k": "y"}], "k": ["ab", "q"]});
    let apart = json!({"o": [{"k": "x", "n": 4}, {"k": "y", "n": 5}]});
    let queries = [
        json!({"document": quick()}),
        json!({"document": tree()}),
        json!({ "document": objects }),
        json!({ "document": apart }),
        json!({"document": {}}),
        json!({"document": {"d": "2999-01-01", "g": "60.1,24.9"}}),
        json!({"document": {"new": {"y": 1}, "k": "a"}}),
        json!({"documents": [quick(), tree(), objects, apart]}),
        json!({"documents": tree()}),
        json!({"document": quick(), "boost": 3}),
    ];
    let bodies = queries.map(|query| json!({"query": percolate(&query)}));
    assert_json_snapshot!(all(&name, bodies).await);
    // The fields of the documents are not added to the mapping.
    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
    assert_eq!(mapping[&name]["mappings"]["properties"]["new"], Value::Null);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn beside_other_queries() {
    let name = index().await;
    let query = percolate(&json!({"document": quick()}));
    let named =
        |name: &str, documents: &Value| percolate(&json!({"name": name, "documents": documents}));
    let two = [
        named("one", &json!([quick()])),
        named("two", &json!([tree(), quick()])),
    ];
    let marked = json!({"fields": {"t": {}}});
    let bodies = [
        json!({"query": {"bool": {"filter": query}}}),
        json!({"query": {"constant_score": {"filter": query, "boost": 2}}}),
        json!({"query": {"bool": {"must": [query, {"ids": {"values": ["term", "best", "near"]}}], "boost": 3}}}),
        json!({"query": {"bool": {"must_not": [query]}}}),
        json!({"query": {"match_all": {}}, "post_filter": query}),
        json!({"query": query, "_source": false, "aggs": {"tags": {"terms": {"field": "k"}}}}),
        json!({"query": {"bool": {"should": two}}}),
        json!({"query": query, "highlight": marked}),
        json!({"query": percolate(&json!({"documents": [quick(), tree()]})), "highlight": marked}),
        json!({"query": {"bool": {"should": two}}, "highlight": marked}),
        json!({"query": {"ids": {"values": ["term"]}}, "fields": ["q"]}),
    ];
    assert_json_snapshot!(all(&name, bodies).await);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn a_document_of_an_index() {
    let name = index().await;
    let of = |more: Value| {
        let mut query = json!({"index": name, "id": "doc"});
        for (name, value) in more.as_object().unwrap() {
            query[name] = value.clone();
        }
        percolate(&query)
    };
    let mut answers = Vec::new();
    for more in [
        json!({}),
        json!({"version": 1}),
        json!({"version": 7}),
        json!({"id": "other"}),
        json!({"index": "no-such-index"}),
        json!({"routing": "doc", "preference": "_local"}),
    ] {
        answers.push(json!([
            more,
            hits(&name, json!({"query": of(more.clone())})).await
        ]));
    }
    let count = json!({"query": of(json!({}))}).to_string();
    let count = ok("POST", &format!("/{name}/_count"), Some(&count)).await;
    answers.push(count["count"].clone());
    assert_json_snapshot!(answers);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn refused() {
    let name = index().await;
    let queries = [
        json!({"percolate": {"document": {}}}),
        json!({"percolate": {"field": "q"}}),
        json!({"percolate": {"field": "q", "document": {}, "documents": [{}]}}),
        json!({"percolate": {"field": "q", "document": {}, "id": "1", "index": "x"}}),
        json!({"percolate": {"field": "q", "id": "9"}}),
        json!({"percolate": {"field": "q", "documents": []}}),
        json!({"percolate": {"field": "q", "document": "x"}}),
        json!({"percolate": {"field": "q", "document": [{}]}}),
        json!({"percolate": {"field": "q", "document": null}}),
        json!({"percolate": {"field": "q", "documents": ["x"]}}),
        json!({"percolate": {"field": "q", "document": {}, "zz": 1}}),
        json!({"percolate": {"field": 5, "document": {}}}),
        json!({"percolate": {"field": "k", "document": {}}}),
        json!({"percolate": {"field": "zz", "document": {}}}),
        json!({"percolate": {"field": "q", "document": {"n": "x"}}}),
        json!({"percolate": "x"}),
    ];
    let bodies = queries.map(|query| json!({ "query": query }));
    assert_json_snapshot!(all(&name, bodies).await);
    delete_index_quietly(&name).await;
}
