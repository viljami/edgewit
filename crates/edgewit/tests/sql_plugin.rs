//! What SQL and PPL offer beside answering statements (ADR 0402): their switches, their counts, and the explanations that
//! differ from OpenSearch's by design. `edgewit-e2e`'s `sql_plugin.rs` compares the rest.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

async fn post(server: &AppServer, path: &str, body: &Value) -> (StatusCode, Value) {
    let answer = server.post(path).json(body).await;
    (answer.status_code(), answer.json())
}

async fn switch(server: &AppServer, name: &str, on: &Value) {
    let body = json!({"transient": {name: on}});
    let changed = server.put("/_plugins/_query/settings").json(&body).await;
    changed.assert_status_ok();
}

async fn with_index() -> AppServer {
    let server = server();
    let body =
        json!({"mappings": {"properties": {"n": {"type": "integer"}, "k": {"type": "keyword"}}}});
    server.put("/a").json(&body).await.assert_status_ok();
    server
}

const SQL_OFF: (&str, &str, &str) = (
    "Invalid SQL query",
    "SQLFeatureDisabledException",
    "Either plugins.sql.enabled or rest.action.multi.allow_explicit_index setting is false",
);
const PPL_OFF: (&str, &str, &str) = (
    "Invalid Query",
    "IllegalAccessException",
    "Either plugins.ppl.enabled or rest.action.multi.allow_explicit_index setting is false",
);

#[rstest]
#[case::sql("plugins.sql.enabled", "_sql", json!({"query": "SELECT 1"}), SQL_OFF)]
#[case::explained("plugins.sql.enabled", "_sql/_explain", json!({"query": "SELECT 1"}), SQL_OFF)]
#[case::closed("plugins.sql.enabled", "_sql/close", json!({"cursor": "n:00"}), SQL_OFF)]
#[case::ppl("plugins.ppl.enabled", "_ppl", json!({"query": "source=a"}), PPL_OFF)]
#[case::explained_ppl("plugins.ppl.enabled", "_ppl/_explain", json!({"query": "source=a"}), PPL_OFF)]
#[tokio::test]
async fn a_language_can_be_switched_off(
    #[case] setting: &str,
    #[case] path: &str,
    #[case] body: Value,
    #[case] (reason, kind, details): (&str, &str, &str),
) {
    let server = with_index().await;
    let path = format!("/_plugins/{path}");

    switch(&server, setting, &json!("false")).await;
    let off = post(&server, &path, &body).await;
    switch(&server, setting, &Value::Null).await;
    let on = post(&server, &path, &body).await;

    let refused = json!({"reason": reason, "type": kind, "details": details});
    assert_eq!(
        off,
        (
            StatusCode::BAD_REQUEST,
            json!({"error": refused, "status": 400})
        )
    );
    assert_ne!(on.1["error"]["type"], json!(kind));
}

#[tokio::test]
async fn one_language_runs_without_the_other() {
    let server = with_index().await;

    switch(&server, "plugins.sql.enabled", &json!(false)).await;
    let ppl = post(&server, "/_plugins/_ppl", &json!({"query": "source=a"})).await;

    assert_eq!(ppl.0, StatusCode::OK);
}

/// All statements of both languages that the process got; other tests of this file add to them.
async fn totals(server: &AppServer, path: &str) -> (u64, u64) {
    let counts: Value = server.get(path).await.json();
    let count = |name: &str| counts[name].as_u64().unwrap_or_else(|| panic!("{name}"));
    (count("request_total"), count("ppl_request_total"))
}

#[tokio::test]
async fn every_statement_counts() {
    let server = with_index().await;
    let before = totals(&server, "/_plugins/_sql/stats").await;
    for (path, body) in [
        ("_sql", json!({"query": "SELECT 1"})),
        ("_sql", json!({"query": "SELEC"})),
        ("_sql/_explain", json!({"query": "SELECT 1"})),
        ("_sql/close", json!({"cursor": "n:00"})),
        ("_ppl", json!({"query": "source=a"})),
        ("_ppl/_explain", json!({"query": "source=nope"})),
    ] {
        post(&server, &format!("/_plugins/{path}"), &body).await;
    }
    let after = totals(&server, "/_plugins/_ppl/stats").await;

    assert!(after.0 >= before.0 + 4, "{before:?} {after:?}");
    assert!(after.1 >= before.1 + 2, "{before:?} {after:?}");
}

#[tokio::test]
async fn ppl_is_explained_as_operators() {
    let server = with_index().await;

    let query =
        json!({"query": "source=a | where k = 'x' | eval m = n + 1 | where m > 2 | fields m"});
    let answer = post(&server, "/_plugins/_ppl/_explain", &query).await;

    let search = "OpenSearchQueryRequest(indexName=a, sourceBuilder={\"from\":0,\"query\":{\"term\":{\"k\":\"x\"}},\
                  \"size\":10000})";
    let scan =
        json!({"name": "OpenSearchIndexScan", "description": {"request": search}, "children": []});
    let eval = json!({"name": "OpenSearchEvalOperator", "description": {"expressions": {"m": "+(n, 1)"}},
                      "children": [scan]});
    let filter = json!({"name": "FilterOperator", "description": {"conditions": ">(m, 2)"}, "children": [eval]});
    let root =
        json!({"name": "ProjectOperator", "description": {"fields": "[m]"}, "children": [filter]});
    assert_eq!(answer, (StatusCode::OK, json!({ "root": root })));
}

#[rstest]
#[case::yaml("format=yaml", "The format [yaml]")]
#[case::simple("mode=simple", "The explain mode [simple]")]
#[case::cost("mode=COST", "The explain mode [cost]")]
#[case::mode_as_a_format("format=extended", "The explain mode [extended]")]
#[tokio::test]
async fn what_only_shows_opensearchs_planner_is_refused(
    #[case] parameter: &str,
    #[case] what: &str,
) {
    let server = with_index().await;

    let path = format!("/_plugins/_ppl/_explain?{parameter}");
    let (status, answer) = post(&server, &path, &json!({"query": "source=a"})).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"]["details"],
        json!(format!("{what} is not supported by Edgewit yet"))
    );
}

#[rstest]
#[case::joined(
    "SELECT x.n FROM a x JOIN a y ON x.n = y.n",
    "The explanation of a JOIN or a subquery"
)]
#[case::tables("SHOW TABLES LIKE 'a'", "The explanation of SHOW and DESCRIBE")]
#[tokio::test]
async fn statements_without_a_tree_of_operators_are_not_explained(
    #[case] statement: &str,
    #[case] what: &str,
) {
    let server = with_index().await;

    let (status, answer) = post(
        &server,
        "/_plugins/_sql/_explain",
        &json!({ "query": statement }),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"]["details"],
        json!(format!("{what} is not supported by Edgewit yet"))
    );
}

#[rstest]
#[case::list("/_plugins/_query/_datasources?x=1")]
#[case::one("/_plugins/_query/_datasources/a?x=1")]
#[case::counts("/_plugins/_ppl/stats?x=1")]
#[tokio::test]
async fn unknown_parameters_are_refused(#[case] path: &str) {
    let answer = server().get(path).await;

    answer.assert_status(StatusCode::BAD_REQUEST);
}
