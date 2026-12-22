//! Fuzzy words on a field with a million distinct terms: a search finds the nearest, and one that would expand to more
//! clauses than the limit is refused.

mod common;

use std::fmt::Write as _;

use axum::http::StatusCode;
use common::server;
use serde_json::{Value, json};

const DOCS: usize = 1000;
const WORDS: usize = 1000;

#[tokio::test]
async fn fuzzy_words_among_a_million_terms_answer_or_are_refused() {
    let server = server();
    server
        .put("/words")
        .json(&json!({"mappings": {"properties": {"t": {"type": "text"}}}}))
        .await
        .assert_status_ok();
    for part in 0..10 {
        let mut lines = String::new();
        for doc in (part * DOCS / 10)..((part + 1) * DOCS / 10) {
            write!(lines, "{{\"index\":{{\"_id\":\"{doc}\"}}}}\n{{\"t\":\"").unwrap();
            for word in 0..WORDS {
                write!(lines, "w{:06} ", doc * WORDS + word).unwrap();
            }
            lines.push_str("\"}\n");
        }
        let answer = server
            .post("/words/_bulk?refresh=true")
            .content_type("application/x-ndjson")
            .bytes(lines.into())
            .await;
        assert_eq!(answer.json::<Value>()["errors"], false);
    }
    let search = |words: Vec<String>| {
        server.post("/words/_search").json(&json!({
            "_source": false,
            "timeout": "30s",
            "query": {"match": {"t": {"query": words.join(" "), "fuzziness": 2}}},
        }))
    };

    let answer = search(vec!["w123456x".to_owned(), "w777".to_owned()]).await;
    answer.assert_status_ok();
    let body = answer.json::<Value>();
    assert_eq!(body["timed_out"], false, "{body}");
    assert_eq!(body["hits"]["hits"][0]["_id"], "123", "{body}");

    let refused = search((0..40).map(|n| format!("w{n:06}")).collect()).await;
    refused.assert_status(StatusCode::BAD_REQUEST);
    let body = refused.json::<Value>();
    let cause = &body["error"]["root_cause"][0];
    assert_eq!(cause["type"], "too_many_clauses", "{body}");
    assert_eq!(cause["reason"], "maxClauseCount is set to 1024", "{body}");
}
