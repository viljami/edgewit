//! Full-text search (M8): the `text` type and its analyzers, and `match`, scored with BM25.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/text/>
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match/>
//!
//! Every search transcript runs on the same documents, written in one bulk with `?refresh=true`, and redacts `took`.

use std::fmt::Write;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

fn mapping() -> Value {
    json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {
            "dynamic": "strict",
            "properties": {
                "title": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
                "body": {"type": "text"},
                "notes": {"type": "text", "analyzer": "stop"},
                "code": {"type": "text", "analyzer": "whitespace", "search_analyzer": "simple"},
                "tags": {"type": "text", "analyzer": "keyword"},
                "k": {"type": "keyword"},
                "n": {"type": "long"}
            }
        }
    })
}

const DOCUMENTS: [&str; 10] = [
    r#"{"title":"The Quick Brown Fox","body":"The quick brown fox jumps over the lazy dog","notes":"the fox and the dog","k":"a","n":1}"#,
    r#"{"title":"Lazy dogs","body":"Dogs sleep all day. The dog is lazy, the dog is happy.","code":"fn main() {}","tags":["Pets","Dogs"],"n":2}"#,
    r#"{"title":"Foxes","body":"A fox, two foxes: fox fox fox!","notes":"a fox is not a dog","k":"b","n":3}"#,
    r#"{"title":"Brown bread","body":"Brown bread with butter and honey","tags":"Food","k":"a"}"#,
    r#"{"title":["Multi","valued title"],"body":["first value","second value with fox"],"n":5}"#,
    r#"{"title":"Numbers 3.14 and U.S.A.","body":"Version 2.0 released in 2026, e-mail news@example.com","code":"X_Y x_y"}"#,
    r#"{"title":"Café naïve résumé","body":"Ünïcödé text, café and CAFE","n":7}"#,
    r#"{"title":"","body":"","notes":"the and a"}"#,
    r#"{"body":"the the the the the the the the the the the the the the the the the the the the the the the the fox"}"#,
    r#"{"title":"Quick quick QUICK","k":"c","n":10}"#,
];

/// A transcript on a fresh index holding [`DOCUMENTS`] with ids `1` to `10`, searchable.
pub(crate) async fn searchable(prefix: &str) -> Transcript {
    let mut t = Transcript::create(prefix, &mapping()).await;
    let mut body = String::new();
    for (n, doc) in DOCUMENTS.iter().enumerate() {
        writeln!(body, "{{\"index\":{{\"_id\":\"{}\"}}}}\n{doc}", n + 1).unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &body).await;
    t
}

/// `POST /{index}/_search` with each body in turn, without `_source` to keep the snapshot short.
pub(crate) async fn search_each(t: &mut Transcript, bodies: &[Value]) {
    for body in bodies {
        let mut body = body.clone();
        body["_source"] = json!(false);
        body["size"] = json!(20);
        t.send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
    }
}

#[tokio::test]
async fn text_fields_in_mappings() {
    let mut t = Transcript::create("text-mapping", &mapping()).await;
    t.send("GET", "/{index}/_mapping", None).await;
    for update in [
        json!({"properties": {"title": {"type": "text", "fields": {"raw": {"type": "keyword"}, "n": {"type": "long"}}}}}),
        json!({"properties": {"code": {"type": "text", "analyzer": "whitespace"}}}),
        json!({"properties": {"body": {"type": "text", "analyzer": "standard"}}}),
        json!({"properties": {"notes": {"type": "text"}}}),
        json!({"properties": {"title": {"type": "text", "fields": {"raw": {"type": "long"}}}}}),
        json!({"properties": {"k": {"type": "text"}}}),
        json!({"properties": {"extra": {"type": "text", "analyzer": "simple"}}}),
        json!({"properties": {"other": {"type": "text", "analyzer": "nope"}}}),
    ] {
        t.send("PUT", "/{index}/_mapping", Some(&update.to_string()))
            .await;
    }
    t.send("GET", "/{index}/_mapping", None).await;
    t.send(
        "PUT",
        "/{index}-bad",
        Some(r#"{"mappings":{"properties":{"a":{"type":"text","analyzer":"nope"}}}}"#),
    )
    .await;
    t.send(
        "PUT",
        "/{index}-bad",
        Some(r#"{"mappings":{"properties":{"a":{"type":"keyword","analyzer":"simple"}}}}"#),
    )
    .await;
    t.send("PUT", "/{index}/_doc/1", Some(r#"{"title":{"a":1}}"#))
        .await;
    t.send(
        "PUT",
        "/{index}/_doc/2",
        Some(r#"{"title":[1,true,"x"],"body":null}"#),
    )
    .await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn match_queries_score_with_bm25() {
    let mut t = searchable("text-match").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"match": {"body": "fox"}}}),
            json!({"query": {"match": {"body": "lazy dog"}}}),
            json!({"query": {"match": {"body": {"query": "lazy dog", "operator": "and"}}}}),
            json!({"query": {"match": {"body": {"query": "LAZY Dog", "operator": "AND"}}}}),
            json!({"query": {"match": {"body": {"query": "fox dog lazy brown", "minimum_should_match": "75%"}}}}),
            json!({"query": {"match": {"body": {"query": "fox dog lazy", "minimum_should_match": -1}}}}),
            json!({"query": {"match": {"body": {"query": "fox fox", "boost": 2.5}}}}),
            json!({"query": {"match": {"title": "quick"}}}),
            json!({"query": {"match": {"title": "multi title"}}}),
            json!({"query": {"match": {"title.raw": "Foxes"}}}),
            json!({"query": {"match": {"title.raw": "foxes"}}}),
            json!({"query": {"match": {"notes": "the dog"}}}),
            json!({"query": {"match": {"notes": {"query": "the and", "zero_terms_query": "all"}}}}),
            json!({"query": {"match": {"notes": {"query": "the and"}}}}),
            json!({"query": {"match": {"code": "X_Y"}}}),
            json!({"query": {"match": {"code": "main()"}}}),
            json!({"query": {"match": {"tags": "Dogs"}}}),
            json!({"query": {"match": {"tags": "dogs"}}}),
            json!({"query": {"match": {"body": {"query": "THE DOG", "analyzer": "whitespace"}}}}),
            json!({"query": {"match": {"title": "u.s.a 3.14"}}}),
            json!({"query": {"match": {"body": "cafe ünïcödé"}}}),
            json!({"query": {"match": {"k": "a"}}}),
            json!({"query": {"match": {"n": "3"}}}),
            json!({"query": {"match": {"n": {"query": "x", "lenient": true}}}}),
            json!({"query": {"match": {"nope": "fox"}}}),
            json!({"query": {"term": {"body": "fox"}}}),
            json!({"query": {"term": {"body": "Fox"}}}),
            json!({"query": {"term": {"title.raw": "Foxes"}}}),
            json!({"query": {"exists": {"field": "title"}}}),
            json!({"query": {"exists": {"field": "notes"}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

/// Lucene counts an `exists` hit total from term statistics while a segment has no deleted documents, which leaves
/// out values without tokens (document 8's `""` title) that the query still returns.
#[tokio::test]
async fn exists_on_text_counts_like_lucene() {
    let mut t = searchable("text-exists").await;
    let exists = json!({"query": {"exists": {"field": "title"}}});
    t.send("POST", "/{index}/_count", Some(&exists.to_string()))
        .await;
    search_each(
        &mut t,
        &[json!({"query": {"bool": {"filter": [{"exists": {"field": "title"}}]}}})],
    )
    .await;
    t.send("DELETE", "/{index}/_doc/1?refresh=true", None).await;
    search_each(&mut t, &[exists]).await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn match_queries_combine_in_bool() {
    let mut t = searchable("text-bool").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"bool": {"should": [{"match": {"body": "fox dog"}}, {"match": {"title": "lazy quick"}}]}}}),
            json!({"query": {"bool": {"must": [{"match": {"body": "dog"}}], "should": [{"match": {"title": "lazy dogs fox"}}]}}}),
            json!({"query": {"bool": {"must": [{"match": {"body": "the"}}, {"match": {"body": "fox"}}, {"match": {"body": "dog"}}]}}}),
            json!({"query": {"bool": {"should": [{"match": {"body": "fox"}}, {"bool": {"should": [{"match": {"title": "quick brown"}}, {"term": {"k": "a"}}]}}], "boost": 1.5}}}),
            json!({"query": {"bool": {"filter": [{"match": {"body": "fox"}}], "must_not": [{"match": {"title": "foxes"}}]}}}),
            json!({"query": {"bool": {"should": [{"match": {"body": {"query": "fox dog", "boost": 2}}}, {"match": {"notes": "fox"}}], "minimum_should_match": 2}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

/// `minimum_should_match` without `should` clauses: nothing matches a required clause, and it is ignored without one.
#[tokio::test]
async fn a_minimum_without_should_clauses_counts_only_beside_required_ones() {
    let mut t = searchable("text-bool-minimum").await;
    let fox = || json!([{"match": {"body": "fox"}}]);
    let bodies = [
        json!({"must_not": fox(), "minimum_should_match": 1}),
        json!({"minimum_should_match": 1}),
        json!({"must": fox(), "minimum_should_match": 1}),
        json!({"filter": fox(), "minimum_should_match": 1}),
    ]
    .map(|bool| json!({"query": {"bool": bool}, "_source": false}));
    search_each(&mut t, &bodies).await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn text_fields_refuse_sorting_aggregations_and_bad_queries() {
    let mut t = searchable("text-errors").await;
    search_each(
        &mut t,
        &[
            json!({"sort": [{"body": "asc"}]}),
            json!({"aggs": {"t": {"terms": {"field": "title"}}}}),
            json!({"aggs": {"t": {"terms": {"field": "title.raw"}}}}),
            json!({"query": {"match": {"body": {"query": "fox", "foo": 1}}}}),
            json!({"query": {"match": {"body": {"operator": "and"}}}}),
            json!({"query": {"match": {"body": null}}}),
            json!({"query": {"match": {"body": {"query": "fox", "operator": "xor"}}}}),
            json!({"query": {"match": {"body": {"query": "fox", "analyzer": "nope"}}}}),
            json!({"query": {"match": {"body": "fox", "title": "fox"}}}),
            json!({"query": {"match": {"body": {"query": "fox", "zero_terms_query": "some"}}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}
