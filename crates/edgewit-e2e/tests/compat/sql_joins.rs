//! `_plugins/_sql` with `JOIN` and with a `SELECT` in the `FROM`, where OpenSearch 3.10.1's SQL plugin answers as SQL
//! says. ADR 0331 has what it answers otherwise.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql/complex/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    sql::{rows, sql},
};

/// Creates two indices, of people and of the departments they work in.
async fn company() -> (String, String) {
    let (emp, dep) = (unique_name("sql-emp"), unique_name("sql-dep"));
    let fields = json!({"mappings": {"properties": {
        "name": {"type": "keyword"}, "dept": {"type": "keyword"}, "pay": {"type": "double"}, "id": {"type": "integer"},
    }}});
    let more = json!({"mappings": {"properties": {
        "code": {"type": "keyword"}, "title": {"type": "keyword"}, "name": {"type": "keyword"}, "boss": {"type": "integer"},
    }}});
    for (index, body) in [(&emp, &fields), (&dep, &more)] {
        assert_eq!(put_index(index, Some(body)).await.status(), StatusCode::OK);
    }
    let docs = [
        (
            &emp,
            json!({"id": 1, "name": "ann", "dept": "a", "pay": 10.5}),
        ),
        (
            &emp,
            json!({"id": 2, "name": "bob", "dept": "b", "pay": 20.0}),
        ),
        (
            &emp,
            json!({"id": 3, "name": "cat", "dept": "a", "pay": 30.0}),
        ),
        (&emp, json!({"id": 4, "name": "dan"})),
        (
            &emp,
            json!({"id": 5, "name": "eve", "dept": "x", "pay": 5.0}),
        ),
        (
            &dep,
            json!({"code": "a", "title": "Alpha", "name": "A", "boss": 3}),
        ),
        (
            &dep,
            json!({"code": "b", "title": "Beta", "name": "B", "boss": 2}),
        ),
        (&dep, json!({"code": "c", "title": "Gamma", "name": "C"})),
    ];
    for (index, doc) in docs {
        let path = format!("/{index}/_doc");
        let (status, _) = call("POST", &path, Some(&doc.to_string())).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    for index in [&emp, &dep] {
        ok("POST", &format!("/{index}/_refresh"), None).await;
    }
    (emp, dep)
}

/// The rows of `answer` in the order of their text: a join promises none.
fn sorted(answer: &(StatusCode, Value)) -> Vec<Value> {
    let mut found = rows(answer).as_array().cloned().unwrap_or_default();
    found.sort_by_key(Value::to_string);
    found
}

/// The rows that each of `statements` answers.
async fn answers(statements: &[(String, Value)]) -> Vec<Vec<Value>> {
    let mut found = Vec::new();
    for (statement, _) in statements {
        found.push(sorted(&sql("", statement).await));
    }
    found
}

fn expected(statements: Vec<(String, Value)>) -> Vec<Vec<Value>> {
    let rows = |(_, rows): (String, Value)| rows.as_array().cloned().unwrap_or_default();
    statements.into_iter().map(rows).collect()
}

#[tokio::test]
async fn a_join_answers_the_rows_that_match() {
    let (emp, dep) = company().await;
    let cases = vec![
        (
            format!("SELECT e.name, d.title FROM {emp} e JOIN {dep} d ON e.dept = d.code"),
            json!([["ann", "Alpha"], ["bob", "Beta"], ["cat", "Alpha"]]),
        ),
        (
            format!(
                "SELECT e.name, title FROM {emp} AS e INNER JOIN {dep} AS d ON d.code = e.dept WHERE e.pay > 15"
            ),
            json!([["bob", "Beta"], ["cat", "Alpha"]]),
        ),
        (
            format!("SELECT e.name, d.title FROM {emp} e LEFT JOIN {dep} d ON e.dept = d.code"),
            json!([
                ["ann", "Alpha"],
                ["bob", "Beta"],
                ["cat", "Alpha"],
                ["dan", null],
                ["eve", null]
            ]),
        ),
        (
            format!(
                "SELECT a.name, b.name FROM {emp} a JOIN {emp} b ON a.dept = b.dept WHERE a.id < 3"
            ),
            json!([["ann", "ann"], ["ann", "cat"], ["bob", "bob"]]),
        ),
        (
            format!("SELECT e.id, d.boss FROM {emp} e CROSS JOIN {dep} d WHERE e.id = 1"),
            json!([[1, 2], [1, 3], [1, null]]),
        ),
        (
            format!(
                "SELECT e.name FROM {emp} e JOIN {dep} d ON e.dept = d.code ORDER BY e.name DESC LIMIT 1"
            ),
            json!([["cat"]]),
        ),
        // OpenSearch joins the values of an `IN` too.
        (
            format!("SELECT e.name FROM {emp} e WHERE e.dept IN (SELECT d.code FROM {dep} d)"),
            json!([["ann"], ["bob"], ["cat"]]),
        ),
    ];
    let found = answers(&cases).await;
    delete_index_quietly(&emp).await;
    delete_index_quietly(&dep).await;

    assert_eq!(found, expected(cases));
}

#[tokio::test]
async fn the_columns_of_a_join_are_named_by_their_tables() {
    let (emp, dep) = company().await;
    let of = async |columns: &str, tables: &str, on: &str| {
        let statement = format!("SELECT {columns} FROM {tables} ON {on}");
        sql("", &statement).await.1["schema"].clone()
    };

    let aliased = format!("{emp} e JOIN {dep} d");
    let named = of("e.name AS who, title", &aliased, "e.dept = d.code").await;
    let every = of("e.id, d.*", &aliased, "e.dept = d.code").await;
    let ambiguous = sql(
        "",
        &format!("SELECT name FROM {aliased} ON e.dept = d.code"),
    )
    .await;
    delete_index_quietly(&emp).await;
    delete_index_quietly(&dep).await;

    assert_eq!(
        named,
        json!([{"name": "e.name", "alias": "who", "type": "keyword"}, {"name": "d.title", "type": "keyword"}])
    );
    // `*` has the fields in an order of its own.
    let mut fields: Vec<&str> = every
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|column| column["name"].as_str())
        .collect();
    fields.sort_unstable();
    assert_eq!(fields, ["d.boss", "d.code", "d.name", "d.title", "e.id"]);
    assert_eq!(ambiguous.0, StatusCode::BAD_REQUEST);
    assert_eq!(ambiguous.1["error"]["type"], "VerificationException");
}

#[tokio::test]
async fn a_join_answers_all_rows_at_once() {
    let (emp, dep) = company().await;
    let statement = format!("SELECT e.name FROM {emp} e JOIN {dep} d ON e.dept = d.code");
    let body = json!({"query": statement, "fetch_size": 2}).to_string();

    let (status, answer) = call("POST", "/_plugins/_sql", Some(&body)).await;
    delete_index_quietly(&emp).await;
    delete_index_quietly(&dep).await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["total"], 3, "{answer}");
    assert_eq!(answer.get("cursor"), None, "{answer}");
}

#[tokio::test]
async fn a_select_reads_the_rows_of_a_select() {
    let (emp, dep) = company().await;
    let cases = vec![
        (
            format!(
                "SELECT t.n FROM (SELECT name AS n, pay FROM {emp} WHERE pay > 6) AS t WHERE t.pay < 25"
            ),
            json!([["ann"], ["bob"]]),
        ),
        (
            format!("SELECT * FROM (SELECT name, pay FROM {emp} ORDER BY name LIMIT 2) AS t"),
            json!([["ann", 10.5], ["bob", 20.0]]),
        ),
        (
            format!(
                "SELECT t.dept, t.c FROM (SELECT dept, count(*) AS c FROM {emp} GROUP BY dept) AS t WHERE t.c > 1"
            ),
            json!([["a", 2]]),
        ),
        (
            format!(
                "SELECT dept, count(*) FROM (SELECT * FROM {emp} WHERE pay > 6) AS t GROUP BY dept"
            ),
            json!([["a", 2], ["b", 1]]),
        ),
        (
            format!("SELECT n + 1 FROM (SELECT id * 2 AS n FROM {emp}) AS t WHERE n > 6"),
            json!([[11], [9]]),
        ),
    ];
    let found = answers(&cases).await;
    let unknown = sql("", &format!("SELECT zz FROM (SELECT name FROM {emp}) AS t")).await;
    delete_index_quietly(&emp).await;
    delete_index_quietly(&dep).await;

    assert_eq!(found, expected(cases));
    assert_eq!(unknown.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        unknown.1["error"]["details"],
        "can't resolve Symbol(namespace=FIELD_NAME, name=zz) in type env"
    );
}

#[tokio::test]
async fn indices_with_a_comma_between_them_are_read_one_after_the_other() {
    let (emp, dep) = company().await;
    let cases = vec![
        (format!("SELECT count(*) FROM {emp}, {dep}"), json!([[8]])),
        (
            format!("SELECT name FROM {emp},{dep} WHERE name < 'b'"),
            json!([["A"], ["B"], ["C"], ["ann"]]),
        ),
        (
            format!("SELECT id, title FROM {emp}, {dep} WHERE pay > 20 OR boss = 2"),
            json!([[3, null], [null, "Beta"]]),
        ),
        (
            format!("SELECT max(id), max(boss) FROM {emp}, {dep}"),
            json!([[5, 3]]),
        ),
    ];
    let found = answers(&cases).await;
    for index in [&emp, &dep] {
        delete_index_quietly(index).await;
    }
    assert_eq!(found, expected(cases));
}
