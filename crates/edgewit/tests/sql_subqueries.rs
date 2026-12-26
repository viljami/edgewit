//! `SELECT`s in the expressions of a statement of SQL (ADR 0332): `IN (SELECT ...)`, `EXISTS` and one value, answered before
//! the statement around them.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

/// A server with people and the departments they work in.
async fn company() -> AppServer {
    let server = server();
    let emp = json!({"mappings": {"properties": {
        "name": {"type": "keyword"}, "dept": {"type": "keyword"}, "pay": {"type": "long"}, "hired": {"type": "date"},
    }}});
    let dep = json!({"mappings": {"properties": {
        "code": {"type": "keyword"}, "title": {"type": "keyword"}, "founded": {"type": "date"},
    }}});
    for (index, body) in [("emp", &emp), ("dep", &dep), ("none", &dep)] {
        let created = server.put(&format!("/{index}")).json(body).await;
        created.assert_status_ok();
    }
    let docs = [
        (
            "emp",
            json!({"name": "ann", "dept": "a", "pay": 10, "hired": "2024-01-31T10:15:30Z"}),
        ),
        (
            "emp",
            json!({"name": "bob", "dept": "b", "pay": 20, "hired": "2023-12-31"}),
        ),
        (
            "emp",
            json!({"name": "cat", "dept": "a", "pay": 30, "hired": "2020-05-01"}),
        ),
        ("emp", json!({"name": "dan"})),
        ("emp", json!({"name": "eve", "dept": "x", "pay": 5})),
        (
            "dep",
            json!({"code": "a", "title": "Alpha", "founded": "2020-05-01"}),
        ),
        (
            "dep",
            json!({"code": "b", "title": "Beta", "founded": "2021-01-01"}),
        ),
        ("dep", json!({"title": "None"})),
    ];
    for (index, doc) in docs {
        let path = format!("/{index}/_doc?refresh=true");
        server
            .post(&path)
            .json(&doc)
            .await
            .assert_status(StatusCode::CREATED);
    }
    server
}

async fn ask(server: &AppServer, body: &Value) -> (StatusCode, Value) {
    let answer = server.post("/_plugins/_sql").json(body).await;
    (answer.status_code(), answer.json())
}

#[rstest]
#[case::among("dept IN (SELECT code FROM dep)", json!(["ann", "bob", "cat"]))]
#[case::not_among("dept NOT IN (SELECT code FROM dep)", json!(["dan", "eve"]))]
#[case::among_some("dept IN (SELECT code FROM dep WHERE title LIKE 'B%')", json!(["bob"]))]
#[case::among_the_first("dept IN (SELECT code FROM dep WHERE code IS NOT NULL ORDER BY code LIMIT 1)", json!(["ann", "cat"]))]
#[case::among_none("dept IN (SELECT code FROM none)", json!([]))]
#[case::an_expression_among("upper(dept) IN (SELECT upper(code) FROM dep)", json!(["ann", "bob", "cat"]))]
#[case::among_groups("pay IN (SELECT max(pay) FROM emp GROUP BY dept)", json!(["bob", "cat", "eve"]))]
#[case::a_time_among("hired IN (SELECT founded FROM dep)", json!(["cat"]))]
#[case::among_the_rows_of_a_join("name IN (SELECT e.name FROM emp e JOIN dep d ON e.dept = d.code WHERE d.title = 'Alpha')", json!(["ann", "cat"]))]
#[case::exists("EXISTS (SELECT * FROM dep WHERE code = 'b')", json!(["ann", "bob", "cat", "dan", "eve"]))]
#[case::exists_not("EXISTS (SELECT * FROM none)", json!([]))]
#[case::not_exists("NOT EXISTS (SELECT * FROM none) AND pay = 5", json!(["eve"]))]
#[case::a_value("pay > (SELECT avg(pay) FROM emp)", json!(["bob", "cat"]))]
#[case::a_value_that_is_not_there("pay > (SELECT max(pay) FROM emp WHERE dept = 'zz')", json!([]))]
#[case::the_latest("hired = (SELECT max(hired) FROM emp)", json!(["ann"]))]
#[case::in_a_sum("pay + (SELECT min(pay) FROM emp) = 15", json!(["ann"]))]
#[case::one_in_another("dept IN (SELECT code FROM dep WHERE founded = (SELECT min(founded) FROM dep))", json!(["ann", "cat"]))]
#[case::a_value_among("(SELECT max(pay) FROM emp) IN (SELECT pay FROM emp) AND pay = 10", json!(["ann"]))]
#[tokio::test]
async fn a_condition_asks_a_subquery(#[case] condition: &str, #[case] expected: Value) {
    let server = company().await;
    let query = format!("SELECT name FROM emp WHERE {condition} ORDER BY name");

    let (status, answer) = ask(&server, &json!({"query": query})).await;

    assert_eq!(status, StatusCode::OK, "{query}: {answer}");
    let rows = answer["datarows"].as_array().into_iter().flatten();
    let names: Value = rows.map(|row| row[0].clone()).collect();
    assert_eq!(names, expected, "{query}");
}

#[rstest]
#[case::a_column(
    "SELECT name, pay - (SELECT avg(pay) FROM emp) AS more FROM emp WHERE pay > 15 ORDER BY pay",
    json!([["bob", 3.75], ["cat", 13.75]])
)]
#[case::no_from("SELECT (SELECT count(*) FROM emp) AS e, (SELECT count(*) FROM dep) AS d", json!([[5, 3]]))]
#[case::in_the_having(
    "SELECT dept, sum(pay) FROM emp GROUP BY dept HAVING sum(pay) > (SELECT avg(pay) FROM emp) ORDER BY dept",
    json!([["a", 40], ["b", 20]])
)]
#[case::in_an_aggregate("SELECT sum(pay * (SELECT count(*) FROM dep)) FROM emp", json!([[195]]))]
#[case::in_the_on(
    "SELECT e.name FROM emp e JOIN dep d ON e.dept = d.code AND e.pay = (SELECT max(pay) FROM emp)",
    json!([["cat"]])
)]
#[case::in_the_from("SELECT n FROM (SELECT name AS n FROM emp WHERE dept IN (SELECT code FROM dep)) AS t ORDER BY n DESC", json!([["cat"], ["bob"], ["ann"]]))]
#[case::in_the_order("SELECT name FROM emp ORDER BY abs(pay - (SELECT max(pay) FROM emp)) DESC LIMIT 1", json!([["eve"]]))]
#[tokio::test]
async fn a_subquery_stands_for_its_value(#[case] query: &str, #[case] expected: Value) {
    let (status, answer) = ask(&company().await, &json!({"query": query})).await;

    assert_eq!(status, StatusCode::OK, "{query}: {answer}");
    assert_eq!(answer["datarows"], expected, "{query}");
}

#[tokio::test]
async fn a_column_of_a_subquery_has_its_type_and_is_named_as_written() {
    let query = "SELECT (SELECT max(hired) FROM emp), (SELECT sum(pay) FROM emp) + 1 AS s";
    let (_, answer) = ask(&company().await, &json!({"query": query})).await;

    assert_eq!(
        answer["schema"],
        json!([
            {"name": "(SELECT max(hired) FROM emp)", "type": "timestamp"},
            {"name": "(SELECT sum(pay) FROM emp) + 1", "alias": "s", "type": "long"},
        ])
    );
    assert_eq!(answer["datarows"], json!([["2024-01-31 10:15:30", 66]]));
}

#[rstest]
#[case::two_rows("pay = (SELECT pay FROM emp)", "must have at most one row")]
#[case::two_columns(
    "pay IN (SELECT pay, name FROM emp)",
    "must have one column, but has 2"
)]
#[case::every_column("pay IN (SELECT * FROM dep)", "must have one column, but has 3")]
#[case::a_field_of_the_statement_around_it(
    "EXISTS (SELECT * FROM dep d WHERE d.code = emp.dept)",
    "can't resolve Symbol(namespace=FIELD_NAME, name=emp.dept) in type env"
)]
#[case::other_types("pay + 1 IN (SELECT code FROM dep)", "= function expected")]
#[tokio::test]
async fn a_subquery_that_does_not_fit_is_refused(#[case] condition: &str, #[case] details: &str) {
    let query = format!("SELECT name FROM emp WHERE {condition}");
    let (status, answer) = ask(&company().await, &json!({"query": query})).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let found = answer["error"]["details"].as_str().unwrap_or_default();
    assert!(found.contains(details), "{found}");
}

/// A page of a cursor would have to ask the subquery again.
#[tokio::test]
async fn a_statement_with_a_subquery_answers_all_rows_at_once() {
    let query = "SELECT name FROM emp WHERE dept IN (SELECT code FROM dep)";
    let (status, answer) = ask(&company().await, &json!({"query": query, "fetch_size": 1})).await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!((&answer["total"], answer.get("cursor")), (&json!(3), None));
}

/// More values than are compared one by one.
#[tokio::test]
async fn a_subquery_may_have_many_values() {
    let server = company().await;
    let mut lines = String::new();
    for n in 0..3_000 {
        lines.push_str("{\"index\":{\"_index\":\"many\"}}\n");
        lines.push_str(&json!({"n": n, "k": format!("k{n}"), "ts": n * 1000}).to_string());
        lines.push('\n');
    }
    let mappings =
        json!({"mappings": {"properties": {"ts": {"type": "date"}, "k": {"type": "keyword"}}}});
    server.put("/many").json(&mappings).await.assert_status_ok();
    let bulk = server
        .post("/_bulk?refresh=true")
        .content_type("application/x-ndjson");
    bulk.bytes(lines.into()).await.assert_status_ok();

    for condition in [
        "n IN (SELECT n FROM many WHERE n >= 1000)",
        "k IN (SELECT k FROM many WHERE n >= 1000)",
        "ts IN (SELECT ts FROM many WHERE n >= 1000)",
        "upper(k) IN (SELECT upper(k) FROM many WHERE n >= 1000)",
        "n * 2 NOT IN (SELECT n * 2 FROM many WHERE n < 1000)",
    ] {
        let query = format!("SELECT count(*), min(n) FROM many WHERE {condition}");
        let (status, answer) = ask(&server, &json!({"query": query})).await;
        assert_eq!(status, StatusCode::OK, "{query}: {answer}");
        assert_eq!(answer["datarows"], json!([[2_000, 1_000]]), "{query}");
    }
}
