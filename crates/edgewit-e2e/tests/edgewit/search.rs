//! `_search` and `_count` behavior the oracle transcripts do not pin.
//!
//! Documented divergence (spec §1, ADR 0008): a body that is not JSON gets `json_parse_exception` with Edgewit's own
//! wording; OpenSearch copies its JSON parser's message, which names Java internals.

use std::fmt::Write;

use edgewit_e2e::base_url;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::index::{delete_index_quietly, put_index, unique_name};

async fn send(method: Method, path: &str, body: String) -> (StatusCode, Value) {
    let response = reqwest::Client::new()
        .request(method, format!("{}{path}", base_url()))
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap())
}

#[tokio::test]
async fn a_body_that_is_not_json_is_refused() {
    let index = unique_name("search-not-json");
    assert_eq!(put_index(&index, None).await.status(), StatusCode::OK);

    for path in [format!("/{index}/_search"), format!("/{index}/_count")] {
        let (status, body) = send(Method::POST, &path, "{not json".to_owned()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {body}");
        assert_eq!(body["error"]["type"], "json_parse_exception", "{path}");
    }
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn search_sees_only_refreshed_documents() {
    let index = unique_name("search-refresh");
    // Never refreshed on a timer, so only the explicit refresh makes the document visible.
    let mapping = json!({
        "settings": {"index.refresh_interval": "-1"},
        "mappings": {"properties": {"k": {"type": "keyword"}}}
    });
    assert_eq!(
        put_index(&index, Some(&mapping)).await.status(),
        StatusCode::OK
    );
    let (status, _) = send(
        Method::PUT,
        &format!("/{index}/_doc/1"),
        json!({"k": "a"}).to_string(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let count_path = format!("/{index}/_count");
    let count = || send(Method::GET, &count_path, String::new());

    let (_, before) = count().await;
    send(Method::POST, &format!("/{index}/_refresh"), String::new()).await;
    let (_, after) = count().await;

    assert_eq!(
        (before["count"].clone(), after["count"].clone()),
        (json!(0), json!(1))
    );
    delete_index_quietly(&index).await;
}

/// Aggregations over an index expression reduce every index's states, as OpenSearch reduces shards. Edgewit's
/// `terms` counts are exact across indices, so `doc_count_error_upper_bound` stays 0 (ADR 0009).
#[tokio::test]
async fn aggregations_span_an_index_expression() {
    let prefix = unique_name("search-aggs");
    let mapping =
        json!({"mappings": {"properties": {"k": {"type": "keyword"}, "n": {"type": "long"}}}});
    for (suffix, docs) in [("a", [("x", 1), ("y", 2)]), ("b", [("x", 3), ("x", 4)])] {
        let index = format!("{prefix}-{suffix}");
        assert_eq!(
            put_index(&index, Some(&mapping)).await.status(),
            StatusCode::OK
        );
        let mut body = String::new();
        for (k, n) in docs {
            writeln!(body, "{{\"index\":{{}}}}\n{{\"k\":\"{k}\",\"n\":{n}}}").unwrap();
        }
        let (status, _) = send(Method::POST, &format!("/{index}/_bulk?refresh=true"), body).await;
        assert_eq!(status, StatusCode::OK);
    }
    let aggs = json!({"size": 0, "aggs": {
        "k": {"terms": {"field": "k"}, "aggs": {"sum": {"sum": {"field": "n"}}}},
        "p": {"percentiles": {"field": "n", "percents": [50]}}
    }});

    let (status, body) = send(
        Method::POST,
        &format!("/{prefix}-*/_search"),
        aggs.to_string(),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["aggregations"]["k"]["buckets"],
        json!([
            {"key": "x", "doc_count": 3, "sum": {"value": 8.0}},
            {"key": "y", "doc_count": 1, "sum": {"value": 2.0}}
        ])
    );
    assert_eq!(body["aggregations"]["p"]["values"]["50.0"], 3.0);
    for suffix in ["a", "b"] {
        delete_index_quietly(&format!("{prefix}-{suffix}")).await;
    }
}

/// Edgewit has no `snowball` analyzer and no scoring `rewrite` (ADR 0011); a query that asks for one is refused with a message that says so.
#[tokio::test]
async fn match_refuses_what_edgewit_does_not_have() {
    let index = unique_name("search-match-unsupported");
    let mapping = json!({"mappings": {"properties": {"t": {"type": "text"}}}});
    assert_eq!(
        put_index(&index, Some(&mapping)).await.status(),
        StatusCode::OK
    );
    let path = format!("/{index}/_search");

    for (query, reason) in [
        (
            json!({"match": {"t": {"query": "fox", "fuzziness": "AUTO", "fuzzy_rewrite": "top_terms_2"}}}),
            "[match] query rewrite [top_terms_2] is not supported by Edgewit",
        ),
        (
            json!({"prefix": {"t": {"value": "fo", "rewrite": "top_terms_2"}}}),
            "[prefix] query rewrite [top_terms_2] is not supported by Edgewit",
        ),
    ] {
        let (status, body) = send(Method::POST, &path, json!({"query": query}).to_string()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"]["reason"], reason);
    }

    let snowball = json!({"query": {"match": {"t": {"query": "fox", "analyzer": "snowball"}}}});
    let (status, body) = send(Method::POST, &path, snowball.to_string()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        body["error"]["root_cause"][0]["reason"],
        "[match] analyzer [snowball] is not supported by Edgewit"
    );
    delete_index_quietly(&index).await;
}

/// `offsets` of `highlight`, which OpenSearch does not have (ADR 0181), on a hit, its inner hits and `top_hits`.
#[tokio::test]
async fn hits_show_where_the_highlighted_words_stand() {
    let index = unique_name("search-offsets");
    let mapping = json!({"mappings": {"properties": {
        "title": {"type": "text"},
        "notes": {"type": "nested", "properties": {"text": {"type": "text"}}},
    }}});
    let created = put_index(&index, Some(&mapping)).await.status();
    assert_eq!(created, StatusCode::OK);
    let doc =
        json!({"title": ["Red fox", "The fox"], "notes": [{"text": "no"}, {"text": "a fox"}]});
    let path = format!("/{index}/_doc/1?refresh=true");
    let (status, _) = send(Method::PUT, &path, doc.to_string()).await;
    assert_eq!(status, StatusCode::CREATED);
    let highlight = json!({"offsets": true, "fields": {"*": {}}});
    let search = json!({
        "query": {"bool": {"must": [
            {"match": {"title": "fox"}},
            {"nested": {"path": "notes", "query": {"match": {"notes.text": "fox"}},
                "inner_hits": {"highlight": highlight}}},
        ]}},
        "highlight": highlight,
        "aggs": {"top": {"top_hits": {"highlight": highlight}}},
    });

    let (_, found) = send(
        Method::POST,
        &format!("/{index}/_search"),
        search.to_string(),
    )
    .await;

    let title = json!({"title": [
        {"value": 0, "start_offset": 4, "end_offset": 7},
        {"value": 1, "start_offset": 4, "end_offset": 7},
    ]});
    let note = json!({"notes.text": [{"value": 0, "start_offset": 2, "end_offset": 5}]});
    let hit = &found["hits"]["hits"][0];
    let inner = &hit["inner_hits"]["notes"]["hits"]["hits"][0];
    let top = &found["aggregations"]["top"]["hits"]["hits"][0];
    assert_eq!(hit["highlight_offsets"]["title"], title["title"], "{found}");
    assert_eq!(inner["highlight_offsets"], note, "{found}");
    assert_eq!(top["highlight_offsets"]["title"], title["title"], "{found}");
    delete_index_quietly(&index).await;
}
