//! `_plugins/_sql`, as OpenSearch 3.10.1's SQL plugin answers it: columns and rows in `jdbc`, `csv` and `raw`,
//! conditions, order, limits, and the errors.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql-ppl-api/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index of four documents: three keyed `a`, `b`, `c`, and one with a key to quote.
pub(crate) async fn people(prefix: &str) -> String {
    let index = unique_name(prefix);
    let body = json!({"mappings": {"properties": {
        "t": {"type": "text"}, "k": {"type": "keyword"}, "n": {"type": "long"}, "i": {"type": "integer"},
        "d": {"type": "double"}, "f": {"type": "float"}, "b": {"type": "boolean"}, "ts": {"type": "date"},
        "o": {"properties": {"x": {"type": "keyword"}}},
    }}});
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    let docs = [
        json!({"t": "quick fox", "k": "a", "n": 5, "i": 1, "d": 1.5, "f": 2.5, "b": true,
               "ts": "2024-01-02T03:04:05.120Z", "o": {"x": "p"}}),
        json!({"t": "lazy dog", "k": "b", "n": 7, "i": 2, "d": 2.5, "b": false, "ts": "2024-02-02"}),
        json!({"k": "c"}),
        json!({"k": "x,y \"q\"", "t": "Hello World", "n": -3}),
    ];
    for (id, doc) in docs.iter().enumerate() {
        let path = format!("/{index}/_doc/{}", id + 1);
        let (status, _) = call("PUT", &path, Some(&doc.to_string())).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    ok("POST", &format!("/{index}/_refresh"), None).await;
    index
}

pub(crate) async fn sql(params: &str, statement: &str) -> (StatusCode, Value) {
    let body = json!({"query": statement}).to_string();
    call("POST", &format!("/_plugins/_sql{params}"), Some(&body)).await
}

pub(crate) fn rows(answer: &(StatusCode, Value)) -> Value {
    assert_eq!(answer.0, StatusCode::OK, "{}", answer.1);
    answer.1["datarows"].clone()
}

#[tokio::test]
async fn select_answers_columns_and_rows() {
    let index = people("sql").await;

    let all = sql("", &format!("SELECT * FROM {index} WHERE k = 'a'")).await;
    let named = sql(
        "",
        &format!("SELECT k AS key, o.x, ts FROM {index} WHERE n >= 5 ORDER BY n DESC"),
    )
    .await;
    delete_index_quietly(&index).await;

    assert_eq!(
        all.1,
        json!({
            "schema": [
                {"name": "b", "type": "boolean"}, {"name": "d", "type": "double"}, {"name": "t", "type": "text"},
                {"name": "f", "type": "float"}, {"name": "i", "type": "integer"}, {"name": "k", "type": "keyword"},
                {"name": "n", "type": "long"}, {"name": "o", "type": "object"}, {"name": "ts", "type": "timestamp"},
            ],
            "datarows": [[true, 1.5, "quick fox", 2.5, 1, "a", 5, {"x": "p"}, "2024-01-02 03:04:05.12"]],
            "total": 1, "size": 1, "status": 200,
        })
    );
    assert_eq!(
        named.1,
        json!({
            "schema": [
                {"name": "k", "alias": "key", "type": "keyword"}, {"name": "o.x", "type": "keyword"},
                {"name": "ts", "type": "timestamp"},
            ],
            "datarows": [["b", null, "2024-02-02 00:00:00"], ["a", "p", "2024-01-02 03:04:05.12"]],
            "total": 2, "size": 2, "status": 200,
        })
    );
}

#[tokio::test]
async fn conditions_order_and_limits_pick_the_rows() {
    let index = people("sql-where").await;
    let keys = |condition: &str| format!("SELECT k FROM {index} WHERE {condition} ORDER BY k");

    let cases = [
        (
            keys("k IN ('a', 'c') OR n BETWEEN 6 AND 8"),
            json!([["a"], ["b"], ["c"]]),
        ),
        (keys("n IS NULL"), json!([["c"]])),
        (
            keys("n != 5 AND NOT b = true"),
            json!([["b"], ["x,y \"q\""]]),
        ),
        (keys("k LIKE 'A%'"), json!([["a"]])),
        (keys("t LIKE 'hello%'"), json!([["x,y \"q\""]])),
        (keys("t = 'quick'"), json!([["a"]])),
        (keys("ts > '2024-01-15'"), json!([["b"]])),
        (
            format!("SELECT k, n FROM {index} ORDER BY n"),
            json!([["c", null], ["x,y \"q\"", -3], ["a", 5], ["b", 7]]),
        ),
        (
            format!("SELECT k FROM {index} ORDER BY n DESC LIMIT 2 OFFSET 1"),
            json!([["a"], ["x,y \"q\""]]),
        ),
    ];
    let mut answers = Vec::new();
    for (statement, _) in &cases {
        answers.push(rows(&sql("", statement).await));
    }
    delete_index_quietly(&index).await;

    for ((statement, expected), answer) in cases.iter().zip(answers) {
        assert_eq!(&answer, expected, "{statement}");
    }
}

#[tokio::test]
async fn csv_and_raw_answer_text() {
    let index = people("sql-csv").await;
    let statement = format!("SELECT k AS key, n, o FROM {index} ORDER BY k");

    let csv = sql("?format=csv", &statement).await;
    let raw = sql("?format=raw", &statement).await;
    let plain = sql("?format=csv&sanitize=false", &statement).await;
    delete_index_quietly(&index).await;

    assert_eq!(
        csv.1,
        json!("key,n,o\na,5,{x=p}\nb,7,\nc,,\n\"x,y \"\"q\"\"\",'-3,")
    );
    assert_eq!(
        raw.1,
        json!("key|n|o\na|5|{x=p}\nb|7|\nc||\n\"x,y \"\"q\"\"\"|-3|")
    );
    assert_eq!(
        plain.1,
        json!("key,n,o\na,5,{x=p}\nb,7,\nc,,\n\"x,y \"\"q\"\"\",-3,")
    );
}

#[tokio::test]
async fn bad_statements_are_refused_as_opensearch_refuses_them() {
    let index = people("sql-bad").await;
    let missing = unique_name("sql-missing");

    let cases = [
        (
            "",
            format!("SELECT FROM {index}"),
            400,
            "ParserException",
            "ERROR. token : FROM, pos : 11".to_owned(),
        ),
        (
            "",
            format!("SELECT k FROM {index} WHERE"),
            400,
            "EOFParserException",
            "EOF".to_owned(),
        ),
        (
            "",
            "SELEC".to_owned(),
            400,
            "SQLFeatureNotSupportedException",
            "Query must start with SELECT, DELETE, SHOW or DESCRIBE: SELEC".to_owned(),
        ),
        (
            "",
            format!("SELECT zz FROM {index}"),
            400,
            "SemanticCheckException",
            "can't resolve Symbol(namespace=FIELD_NAME, name=zz) in type env".to_owned(),
        ),
        (
            "",
            format!("SELECT k FROM {missing}"),
            404,
            "IndexNotFoundException",
            format!(
                "[{missing}] IndexNotFoundException[no such index [{missing}]]\nFor more details, please send request for Json format to see the raw response from OpenSearch engine."
            ),
        ),
        (
            "?format=json",
            format!("SELECT k FROM {index}"),
            400,
            "IllegalArgumentException",
            "Failed to create executor due to unknown response format: json".to_owned(),
        ),
    ];
    let mut answers = Vec::new();
    for (params, statement, ..) in &cases {
        answers.push(sql(params, statement).await);
    }
    let payload = call("POST", "/_plugins/_sql", Some(r#"{"q":"SELECT 1"}"#)).await;
    delete_index_quietly(&index).await;

    for ((_, statement, status, kind, details), (got, answer)) in cases.iter().zip(answers) {
        assert_eq!(got.as_u16(), *status, "{statement}: {answer}");
        assert_eq!(answer["status"], *status, "{statement}");
        assert_eq!(answer["error"]["type"], *kind, "{statement}");
        assert_eq!(answer["error"]["details"], details.as_str(), "{statement}");
    }
    assert_eq!(
        payload.1,
        json!({"error": {"reason": "Invalid SQL query", "details": "Failed to parse request payload",
                         "type": "IllegalArgumentException"}, "status": 400})
    );
}

/// A `WHERE` of a hundred `OR`s, or of `AND`s, still runs: a long chain of conditions is no deeper a query.
#[tokio::test]
async fn long_chains_of_conditions_pick_the_rows() {
    let index = people("sql-chains").await;
    let ors = (0..100)
        .map(|n| format!("n = {n}"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let ands = vec!["n > -10"; 100].join(" AND ");
    let picked_by_or =
        rows(&sql("", &format!("SELECT k FROM {index} WHERE {ors} ORDER BY k")).await);
    let picked_by_and = rows(
        &sql(
            "",
            &format!("SELECT k FROM {index} WHERE {ands} ORDER BY k"),
        )
        .await,
    );
    delete_index_quietly(&index).await;
    assert_eq!(picked_by_or, json!([["a"], ["b"]]));
    assert_eq!(picked_by_and, json!([["a"], ["b"], ["x,y \"q\""]]));
}
