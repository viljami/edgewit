//! Where the documents in a `more_like_this` are looked for, and what of them goes into the search.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, RawQuery},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use axum_test::TestServer;
use rstest::rstest;
use serde_json::{Value, json};

use crate::indexed_shapes::layer;

/// Answers for the words of a document with where it was asked for, and any other request with its body. The indices `a` and
/// `b` have every document; `both` is an alias of the two.
fn server() -> TestServer {
    let words = async |Path((index, id)): Path<(String, String)>,
                       RawQuery(query): RawQuery,
                       headers: HeaderMap,
                       body: Bytes|
           -> Response {
        if !headers.contains_key("x-caller") {
            return (StatusCode::UNAUTHORIZED, "who?").into_response();
        }
        let refused = |kind: &str| {
            let error = json!({"error": {"type": kind, "reason": kind}});
            (StatusCode::BAD_REQUEST, Json(error)).into_response()
        };
        match (index.as_str(), id.as_str()) {
            ("both", _) => return refused("illegal_argument_exception"),
            (_, "unrouted") => return refused("routing_missing_exception"),
            (_, "secret") => return refused("security_exception"),
            (_, "closed") => return refused("index_closed_exception"),
            (_, "none") => return Json(json!({"_index": index, "found": false})).into_response(),
            _ => {}
        }
        let asked: Value = serde_json::from_slice(&body).unwrap();
        let from = format!("{index}/{id}?{}", query.unwrap_or_default());
        let terms = json!({from: {"term_freq": 1}, asked["fields"].to_string(): {"term_freq": 2}});
        let answer = json!({"_index": index, "term_vectors": {"t": {"terms": terms}}});
        Json(answer).into_response()
    };
    let search =
        async |Path(target): Path<String>, RawQuery(query): RawQuery, body: Bytes| -> Response {
            let asked: Value = serde_json::from_slice(&body).unwrap();
            if asked["query"].get("ids").is_none() {
                return body.into_response();
            }
            assert_eq!(query.as_deref(), Some("ignore_unavailable=true"));
            assert_eq!(asked["query"], json!({"ids": {"values": ["1"]}}));
            let indices: &[&str] = if target == "a,x" {
                &["a"]
            } else {
                &["a", "a", "b"]
            };
            let hits: Vec<Value> = indices
                .iter()
                .map(|index| json!({"_index": index}))
                .collect();
            Json(json!({"hits": {"hits": hits}})).into_response()
        };
    let router = Router::new()
        .route("/{index}/_termvectors/{id}", get(words))
        .route("/{index}/_search", post(search))
        .fallback(async |body: Bytes| body);
    TestServer::new(layer(router, std::sync::Arc::default()))
}

async fn sent(path: &str, body: &str) -> String {
    let request = server().post(path).add_header("x-caller", "kirk");
    let answer = request.text(body).await;
    answer.assert_status_ok();
    answer.text()
}

fn asked(item: &Value) -> String {
    json!({"query": {"more_like_this": {"like": item}}}).to_string()
}

/// What a search at `path` is given for `item`.
async fn given(path: &str, item: &Value) -> Value {
    let filled: Value = serde_json::from_str(&sent(path, &asked(item)).await).unwrap();
    filled["query"]["more_like_this"]["like"].clone()
}

const ALL: &str = "[\"*\"]";

#[rstest]
#[case::of_the_index("/a/_search", json!({"_id": "1"}), json!({"a": {"t": {"a/1?": 1, ALL: 2}}}))]
#[case::routed("/a%20b/_search", json!({"_id": "1", "routing": "r"}), json!({"a b": {"t": {"a b/1?routing=r": 1, ALL: 2}}}))]
#[case::of_another("/a/_search", json!({"_id": "1", "_index": "x"}), json!({"": {"t": {"x/1?": 1, ALL: 2}}}))]
#[case::its_fields("/a/_count", json!({"_id": "1", "fields": ["t"]}), json!({"a": {"t": {"a/1?": 1, "[\"t\"]": 2}}}))]
#[case::one_with_the_document("/a,x/_search", json!({"_id": "1"}), json!({"a": {"t": {"a/1?": 1, ALL: 2}}}))]
#[case::several(
    "/both/_search", json!({"_id": "1"}), json!({"a": {"t": {"a/1?": 1, ALL: 2}}, "b": {"t": {"b/1?": 1, ALL: 2}}})
)]
#[case::everywhere(
    "/_search", json!({"_id": "1"}), json!({"a": {"t": {"a/1?": 1, ALL: 2}}, "b": {"t": {"b/1?": 1, ALL: 2}}})
)]
#[case::missing("/a/_search", json!({"_id": "none"}), json!({}))]
#[case::not_allowed("/a/_search", json!({"_id": "secret"}), json!({}))]
#[case::of_the_request("/a/_search", json!({"doc": {"t": "x"}}), json!(null))]
#[case::of_the_request_as_another_would_split_it(
    "/a/_search", json!({"doc": {"t": "x"}, "_index": "x"}), json!({"": {"t": {"x/_id_for_tv_api?": 1, "null": 2}}})
)]
#[case::unreadable("/a/_search", json!({"id": "1"}), json!(null))]
#[tokio::test]
async fn a_search_is_given_the_words(
    #[case] path: &str,
    #[case] item: Value,
    #[case] words: Value,
) {
    assert_eq!(given(path, &item).await["_edgewit_shape"], words);
}

#[tokio::test]
async fn a_search_is_told_that_a_routing_is_missing() {
    let item = given("/a/_search", &json!({"_id": "unrouted"})).await;
    let why = json!(["illegal_argument_exception", "routing_missing_exception"]);
    assert_eq!(item["_edgewit_refused"], why);
}

#[tokio::test]
async fn a_search_is_told_that_an_index_is_closed() {
    let item = given("/a/_search", &json!({"_id": "closed"})).await;
    assert_eq!(item["_edgewit_refused"][0], "index_closed_exception");
}

/// Both lists of a query, and each in the order of the request.
#[tokio::test]
async fn every_document_gets_its_own_words() {
    let query = r#"{"more_like_this": {"unlike": {"_id": "1"}, "like": ["x", {"_id": "2"}, {"_id": "3"}], "fields": ["t"]}}"#;
    let filled: Value = serde_json::from_str(
        &sent("/a/_search", &format!("{{\"query\": {query}, \"x\": 1}}")).await,
    )
    .unwrap();
    let query = &filled["query"]["more_like_this"];
    for (id, item) in [
        ("1", &query["unlike"]),
        ("2", &query["like"][1]),
        ("3", &query["like"][2]),
    ] {
        let from = format!("a/{id}?");
        assert_eq!(item["_edgewit_shape"]["a"]["t"][&from], 1, "{filled}");
    }
}

#[tokio::test]
async fn a_line_of_a_msearch_names_the_index_of_the_next() {
    let search = asked(&json!({"_id": "1"}));
    let body = format!(
        "{{\"index\": \"b\"}}\n{search}\n{{}}\n{search}\n{{\"index\": [\"a\", \"x\"]}}\n{search}\n"
    );
    let filled = sent("/a/_msearch", &body).await;
    let lines: Vec<&str> = filled.split('\n').collect();
    for (line, from) in [(1, "b/1?"), (3, "a/1?"), (5, "a/1?")] {
        assert!(lines[line].contains(from), "{filled}");
    }
}

#[rstest]
#[case::of_the_index("/a/_search")]
#[case::everywhere("/both/_search")]
#[tokio::test]
async fn a_caller_who_is_not_known_gets_the_answer_of_the_read(#[case] path: &str) {
    let answer = server().post(path).text(asked(&json!({"_id": "1"}))).await;
    answer.assert_status(StatusCode::UNAUTHORIZED);
    answer.assert_text("who?");
}
