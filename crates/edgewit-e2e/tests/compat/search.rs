//! `GET|POST /{index}/_search` and `_count` with structured queries, paging, sorting and `_source` filtering.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>
//! <https://docs.opensearch.org/3.10/query-dsl/term/index/>
//!
//! Every transcript runs on the same eight documents, written in one bulk with `?refresh=true`, and redacts `took`.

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
                "k": {"type": "keyword"},
                "n": {"type": "long"},
                "price": {"type": "double"},
                "ratio": {"type": "float"},
                "at": {"type": "date"},
                "flag": {"type": "boolean"},
                "tags": {"type": "keyword"},
                "meta": {"properties": {"tag": {"type": "keyword"}}}
            }
        }
    })
}

const DOCUMENTS: [&str; 8] = [
    r#"{"k":"a","n":1,"price":1.5,"ratio":0.1,"at":"2026-01-01T00:00:00Z","flag":true,"tags":["x","y"],"meta":{"tag":"m1"}}"#,
    r#"{"k":"b","n":2,"price":2.5,"at":"2026-01-02T00:00:00Z","flag":false,"tags":["y"]}"#,
    r#"{"k":"a","n":3,"price":10,"ratio":1.5,"at":"2026-01-03","flag":true}"#,
    r#"{"k":"c","n":-4,"at":"2025-12-31T23:59:59.999Z","tags":[]}"#,
    r#"{"k":"b","n":5,"price":0.1,"flag":false,"meta":{"tag":"m2"}}"#,
    r#"{"n":6,"at":1767312000000}"#,
    r#"{"k":"A","price":-1,"tags":"z"}"#,
    r#"{"k":"a b","n":9223372036854775807}"#,
];

/// A transcript on a fresh index holding [`DOCUMENTS`] with ids `1` to `8`, searchable.
async fn searchable(prefix: &str) -> Transcript {
    let mut t = Transcript::create(prefix, &mapping()).await;
    load(&mut t, "/{index}/_bulk?refresh=true").await;
    t
}

async fn load(t: &mut Transcript, path: &str) {
    let mut body = String::new();
    for (n, doc) in DOCUMENTS.iter().enumerate() {
        writeln!(body, "{{\"index\":{{\"_id\":\"{}\"}}}}\n{doc}", n + 1).unwrap();
    }
    t.setup("POST", path, &body).await;
}

/// `POST /{index}/_search` with each body in turn.
async fn search_each(t: &mut Transcript, bodies: &[Value]) {
    for body in bodies {
        t.send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
    }
}

#[tokio::test]
async fn search_pages_through_all_documents() {
    let mut t = searchable("search-paging").await;
    t.send("GET", "/{index}/_search", None).await;
    search_each(
        &mut t,
        &[
            json!({"query": {"match_all": {}}}),
            json!({"query": {"match_all": {"boost": 2}}}),
            json!({"from": 2, "size": 3}),
            json!({"size": 0}),
            json!({"from": 7, "size": 5}),
            json!({"from": 20}),
            json!({"track_total_hits": false, "size": 1}),
            json!({"track_total_hits": 3, "size": 1}),
            json!({"track_total_hits": true, "size": 1}),
            json!({}),
        ],
    )
    .await;
    t.send("GET", "/{index}/_search?size=2&from=1", None).await;
    t.send(
        "GET",
        "/{index}/_search",
        Some(r#"{"size":1,"query":{"match_all":{}}}"#),
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn search_term_level_queries() {
    let mut t = searchable("search-terms").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"term": {"k": "a"}}}),
            json!({"query": {"term": {"k": {"value": "a", "boost": 2}}}}),
            json!({"query": {"term": {"k": "A"}}}),
            json!({"query": {"term": {"k": "a b"}}}),
            json!({"query": {"term": {"n": 3}}}),
            json!({"query": {"term": {"n": "3"}}}),
            json!({"query": {"term": {"n": 9_223_372_036_854_775_807_i64}}}),
            json!({"query": {"term": {"price": 2.5}}}),
            json!({"query": {"term": {"price": 10}}}),
            json!({"query": {"term": {"ratio": 0.1}}}),
            json!({"query": {"term": {"flag": true}}}),
            json!({"query": {"term": {"flag": "false"}}}),
            json!({"query": {"term": {"at": "2026-01-03"}}}),
            json!({"query": {"term": {"at": 1_767_312_000_000_i64}}}),
            json!({"query": {"term": {"tags": "y"}}}),
            json!({"query": {"term": {"meta.tag": "m1"}}}),
            json!({"query": {"term": {"nope": "a"}}}),
            json!({"query": {"terms": {"k": ["a", "c"]}}}),
            json!({"query": {"terms": {"n": [1, 5, 7]}}}),
            json!({"query": {"ids": {"values": ["1", "5", "missing"]}}}),
            json!({"query": {"exists": {"field": "price"}}}),
            json!({"query": {"exists": {"field": "meta"}}}),
            json!({"query": {"exists": {"field": "tags"}}}),
            json!({"query": {"exists": {"field": "nope"}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn search_range_queries() {
    let mut t = searchable("search-range").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"range": {"n": {"gt": 1, "lte": 5}}}}),
            json!({"query": {"range": {"n": {"gte": "2", "lt": 6}}}}),
            json!({"query": {"range": {"price": {"gte": 2.5}}}}),
            json!({"query": {"range": {"price": {"lt": 0}}}}),
            json!({"query": {"range": {"ratio": {"gt": 0.1}}}}),
            json!({"query": {"range": {"at": {"gte": "2026-01-01", "lt": "2026-01-03"}}}}),
            json!({"query": {"range": {"at": {"gte": "01/01/2026", "format": "dd/MM/yyyy"}}}}),
            json!({"query": {"range": {"at": {"gt": "2026-01-01||+1d"}}}}),
            json!({"query": {"range": {"at": {"lte": "2026-01-01||/d"}}}}),
            json!({"query": {"range": {"at": {"gte": "now-100y", "lt": "now+100y"}}}}),
            json!({"query": {"range": {"at": {"lt": "now-100y"}}}}),
            json!({"query": {"range": {"k": {"gte": "a", "lt": "b"}}}}),
            json!({"query": {"range": {"n": {"gte": 2, "boost": 3}}}}),
            json!({"query": {"range": {"nope": {"gte": 1}}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn search_bool_queries() {
    let mut t = searchable("search-bool").await;
    search_each(
        &mut t,
        &[
            json!({"query": {"bool": {"must": [{"term": {"k": "a"}}, {"range": {"n": {"gte": 2}}}]}}}),
            json!({"query": {"bool": {"should": [{"term": {"k": "a"}}, {"term": {"flag": false}}]}}}),
            json!({"query": {"bool": {"should": [{"term": {"k": "a"}}, {"term": {"flag": true}}], "minimum_should_match": 2}}}),
            json!({"query": {"bool": {"must_not": [{"exists": {"field": "k"}}]}}}),
            json!({"query": {"bool": {"filter": [{"term": {"k": "b"}}]}}}),
            json!({"query": {"bool": {"must": {"term": {"k": "a"}}, "filter": {"term": {"flag": true}}}}}),
            json!({"query": {"bool": {"must": {"match_all": {}}, "should": {"term": {"k": "b"}}}}}),
            json!({"query": {"bool": {"filter": {"term": {"k": "a"}}, "should": [{"term": {"n": 1}}]}}}),
            json!({"query": {"bool": {"must": [{"bool": {"should": [{"term": {"n": 1}}, {"term": {"n": 2}}]}}], "must_not": {"term": {"flag": false}}}}}),
            json!({"query": {"bool": {}}}),
            json!({"query": {"bool": {"filter": {"term": {"k": "a"}}, "boost": 2}}}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn search_sorts_and_searches_after() {
    let mut t = searchable("search-sort").await;
    search_each(
        &mut t,
        &[
            json!({"sort": ["n"]}),
            json!({"sort": [{"n": "desc"}], "size": 3}),
            json!({"sort": [{"price": {"order": "asc"}}]}),
            json!({"sort": [{"price": {"order": "desc", "missing": "_first"}}]}),
            json!({"sort": [{"k": "asc"}, {"n": "desc"}]}),
            json!({"sort": [{"at": "desc"}]}),
            json!({"sort": [{"flag": "asc"}, "_doc"]}),
            json!({"sort": [{"tags": "asc"}]}),
            json!({"sort": [{"tags": "desc"}]}),
            json!({"sort": ["_doc"], "size": 2}),
            json!({"sort": ["_score"], "query": {"term": {"k": "b"}}}),
            json!({"sort": "n", "size": 2}),
            json!({"query": {"term": {"k": "a"}}, "sort": [{"n": "asc"}], "track_scores": true}),
            json!({"sort": [{"n": "asc"}], "search_after": [2], "size": 2}),
            json!({"sort": [{"k": "asc"}, {"n": "asc"}], "search_after": ["a", 1]}),
            json!({"sort": [{"nope": "asc"}]}),
            json!({"search_after": [2]}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn search_filters_source() {
    let mut t = searchable("search-source").await;
    let first = json!({"ids": {"values": ["1"]}});
    search_each(
        &mut t,
        &[
            json!({"query": first, "_source": false}),
            json!({"query": first, "_source": ["k", "meta.*"]}),
            json!({"query": first, "_source": "n"}),
            json!({"query": first, "_source": {"includes": ["n", "tags"], "excludes": ["tags"]}}),
            json!({"query": first, "_source": {"excludes": ["meta", "at"]}}),
            json!({"query": first, "_source": ["nope"]}),
        ],
    )
    .await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn count_counts_matching_documents() {
    let mut t = searchable("search-count").await;
    t.send("GET", "/{index}/_count", None).await;
    t.send(
        "POST",
        "/{index}/_count",
        Some(r#"{"query":{"term":{"k":"a"}}}"#),
    )
    .await;
    t.send(
        "GET",
        "/{index}/_count",
        Some(r#"{"query":{"range":{"n":{"gt":2}}}}"#),
    )
    .await;
    t.send("POST", "/{index}/_count", Some(r#"{"query":{"bogus":{}}}"#))
        .await;
    t.send("POST", "/{index}/_count", Some(r#"{"size":1}"#))
        .await;
    t.send("POST", "/{index}-missing/_count", None).await;
    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn search_refuses_bad_requests() {
    let mut t = searchable("search-errors").await;
    t.send("POST", "/{index}-missing/_search", None).await;
    t.send("POST", "/{index}/_search", Some("{not json")).await;
    search_each(
        &mut t,
        &[
            json!({"query": {"bogus": {}}}),
            json!({"nope": 1}),
            json!({"size": -1}),
            json!({"from": -1}),
            json!({"from": 9999, "size": 2}),
            json!({"query": {"term": {"n": "abc"}}}),
            json!({"query": {"range": {"n": {"gt": "abc"}}}}),
            json!({"query": {"range": {"at": {"gt": "yesterday"}}}}),
            json!({"query": {"term": {"k": {"value": "a", "bogus": 1}}}}),
            json!({"query": {"term": {}}}),
            json!({"query": {"bool": {"must": [{"bogus": {}}]}}}),
            json!({"query": {"bool": {"nope": []}}}),
            json!({"query": {"match_all": {}, "term": {"k": "a"}}}),
            json!({"sort": [{"n": "sideways"}]}),
            json!({"sort": [{"n": "asc"}], "search_after": [1, 2]}),
        ],
    )
    .await;
    t.send("POST", "/{index}/_search?unknown=1", None).await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn search_spans_an_index_expression() {
    let mut t = searchable("search-multi").await;
    t.setup("PUT", "/{index}-b", &mapping().to_string()).await;
    load(&mut t, "/{index}-b/_bulk?refresh=true").await;
    search_each(&mut t, &[json!({"query": {"term": {"k": "c"}}})]).await;
    t.send(
        "POST",
        "/{index},{index}-b/_search",
        Some(r#"{"query":{"term":{"k":"c"}},"sort":["_doc"]}"#),
    )
    .await;
    t.send(
        "POST",
        "/{index}*/_search",
        Some(r#"{"sort":[{"n":"desc"},{"_index":"asc"}],"size":4}"#),
    )
    .await;
    t.send("GET", "/{index}*/_count", None).await;
    t.setup("DELETE", "/{index}-b", "").await;
    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}
