//! Requests that nest without end are refused, and the server stays up. Parsers and query trees recurse as deep as
//! a request nests; past OpenSearch's limits (200 groups in `query_string`, 1000 in `simple_query_string`, 1000 for
//! SQL and PPL expressions) the request fails with a 400 instead of overflowing a thread's stack, which would abort
//! the whole server.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, put_index, unique_name},
    response::get,
};

const DEEP: usize = 50_000;

fn nested(open: &str, inner: &str, close: &str) -> String {
    format!("{}{inner}{}", open.repeat(DEEP), close.repeat(DEEP))
}

fn chain(item: &str, operator: &str) -> String {
    vec![item; DEEP].join(operator)
}

/// `POST path` with `body` (with `{index}` replaced by `index`), its status and its answer.
async fn post(path: &str, body: &Value, index: &str) -> (StatusCode, Value) {
    let response = reqwest::Client::new()
        .post(format!(
            "{}{}",
            edgewit_e2e::base_url(),
            path.replace("{index}", index)
        ))
        .header("content-type", "application/json")
        .body(body.to_string().replace("{index}", index))
        .send()
        .await
        .expect("the server answers instead of closing the connection");
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[rstest]
#[case::query_string_groups("/{index}/_search", json!({"query": {"query_string": {"query": nested("(", "a", ")")}}}))]
#[case::simple_query_string_groups(
    "/{index}/_search",
    json!({"query": {"simple_query_string": {"query": nested("(", "a", ")")}}})
)]
#[case::sql_parentheses("/_plugins/_sql", json!({"query": format!("SELECT {} FROM {{index}}", nested("(", "1", ")"))}))]
#[case::sql_negations("/_plugins/_sql", json!({"query": format!("SELECT * FROM {{index}} WHERE {}n = 1", "NOT ".repeat(DEEP))}))]
#[case::sql_minus_signs("/_plugins/_sql", json!({"query": format!("SELECT {}1 FROM {{index}}", "-".repeat(DEEP))}))]
#[case::sql_or_chain("/_plugins/_sql", json!({"query": format!("SELECT * FROM {{index}} WHERE {}", chain("n = 1", " OR "))}))]
#[case::sql_sum_chain("/_plugins/_sql", json!({"query": format!("SELECT {} FROM {{index}}", chain("1", "+"))}))]
#[case::ppl_parentheses("/_plugins/_ppl", json!({"query": format!("source={{index}} | where {}", nested("(", "n=1", ")"))}))]
#[case::ppl_negations("/_plugins/_ppl", json!({"query": format!("source={{index}} | where {}n=1", "not ".repeat(DEEP))}))]
#[case::ppl_or_chain("/_plugins/_ppl", json!({"query": format!("source={{index}} | where {}", chain("n=1", " or "))}))]
#[tokio::test]
async fn deeply_nested_requests_are_refused_and_the_server_stays_up(
    #[case] path: &str,
    #[case] body: Value,
) {
    let index = unique_name("nesting");
    assert_eq!(put_index(&index, None).await.status(), StatusCode::OK);

    let (status, answer) = post(path, &body, &index).await;
    delete_index_quietly(&index).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        get("/").await.status(),
        StatusCode::OK,
        "the server is still up"
    );
}

/// SQL and PPL statements with up to 1000 operators and parentheses still run.
#[rstest]
#[case::sql("/_plugins/_sql", json!({"query": format!("SELECT {}1{} FROM {{index}}", "(".repeat(999), ")".repeat(999))}))]
#[case::ppl("/_plugins/_ppl", json!({"query": format!("source={{index}} | eval x = {}", vec!["1"; 990].join("+"))}))]
#[tokio::test]
async fn expressions_up_to_the_limit_still_run(#[case] path: &str, #[case] body: Value) {
    let index = unique_name("nesting-ok");
    assert_eq!(put_index(&index, None).await.status(), StatusCode::OK);

    let (status, answer) = post(path, &body, &index).await;
    delete_index_quietly(&index).await;

    assert_eq!(status, StatusCode::OK, "{answer}");
}
