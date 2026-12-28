//! The functions, conditions and types of SQL's columns and of PPL's `eval`, as OpenSearch 3.10.1's SQL plugin answers
//! them on five documents, one of them without a date and one without a fraction.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/functions/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    sql::sql,
    sql_function_lists::{CHOICES, DATE_SUMS, DATES, NUMBERS, TEXTS},
};

/// An index of five documents: a key, a whole number, a fraction, a date, a boolean and a text.
pub async fn values(prefix: &str) -> String {
    // OpenSearch compiles a script for each expression, and refuses more than 75 of them in five minutes. A server
    // without the setting compiles none.
    let rate = json!({"transient": {"script.max_compilations_rate": "10000/1m"}});
    call("PUT", "/_cluster/settings", Some(&rate.to_string())).await;
    let index = unique_name(prefix);
    let body = json!({"mappings": {"properties": {
        "k": {"type": "keyword"}, "n": {"type": "integer"}, "f": {"type": "double"}, "ts": {"type": "date"},
        "b": {"type": "boolean"}, "t": {"type": "text"},
    }}});
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    let docs = [
        json!({"k": "a", "n": 1, "f": 1.5, "ts": "2024-01-31T10:15:30Z", "b": true, "t": "hello a"}),
        json!({"k": "b", "n": 2, "f": 2.5, "ts": "2024-02-29T23:59:59.123Z", "b": false, "t": "hello b"}),
        json!({"k": "a", "n": 3, "ts": "2023-12-31T00:00:00Z", "b": true, "t": "hello a"}),
        json!({"k": "c", "n": -4, "f": 0.5, "t": "hello c"}),
        json!({"k": "Ab", "n": 5, "f": 9.0, "ts": "1999-07-04T12:00:00Z", "b": false, "t": "hello Ab"}),
    ];
    for (id, doc) in docs.iter().enumerate() {
        let path = format!("/{index}/_doc/{id}");
        let (status, _) = call("PUT", &path, Some(&doc.to_string())).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    ok("POST", &format!("/{index}/_refresh"), None).await;
    index
}

pub async fn ppl(query: &str) -> (StatusCode, Value) {
    let body = json!({"query": query}).to_string();
    call("POST", "/_plugins/_ppl", Some(&body)).await
}

/// Each of `columns` with its type and its value on every row, a line each.
pub fn lines(columns: &[&str], (status, answer): &(StatusCode, Value)) -> String {
    assert_eq!(*status, StatusCode::OK, "{answer}");
    let rows: Vec<&Value> = answer["datarows"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let mut lines = Vec::new();
    for (at, column) in columns.iter().enumerate() {
        let kind = answer["schema"][at]["type"].as_str().unwrap_or_default();
        let mut values: Vec<String> = rows.iter().map(|row| row[at].to_string()).collect();
        // A value that is the same on every row is shown once.
        if values.windows(2).all(|pair| pair[0] == pair[1]) {
            values.truncate(1);
        }
        lines.push(format!("{column} | {kind} | {}", values.join(" ")));
    }
    lines.join("\n")
}

/// The answers of SQL and of PPL to each expression of a list, which says for each whether the two take it.
async fn answers(prefix: &str, list: &[(&str, &str)]) -> (String, String) {
    let index = values(prefix).await;
    let of = |language: &str| -> Vec<&str> {
        list.iter()
            .filter(|(languages, _)| languages.contains(language))
            .map(|(_, expression)| *expression)
            .collect()
    };
    let (in_sql, in_ppl) = (of("s"), of("p"));

    let selected = sql(
        "",
        &format!("SELECT {} FROM {index} ORDER BY k, n", in_sql.join(", ")),
    )
    .await;
    let named: Vec<String> = in_ppl
        .iter()
        .enumerate()
        .map(|(at, text)| format!("c{at} = {text}"))
        .collect();
    let shown: Vec<String> = (0..in_ppl.len()).map(|at| format!("c{at}")).collect();
    let query = format!(
        "source={index} | sort k, n | eval {} | fields {}",
        named.join(", "),
        shown.join(", ")
    );
    let evaluated = ppl(&query).await;
    delete_index_quietly(&index).await;

    (lines(&in_sql, &selected), lines(&in_ppl, &evaluated))
}

#[tokio::test]
async fn mathematical_functions() {
    let (sql, ppl) = answers("fn-numbers", NUMBERS).await;

    insta::assert_snapshot!("mathematical_functions_in_sql", sql);
    insta::assert_snapshot!("mathematical_functions_in_ppl", ppl);
}

#[tokio::test]
async fn string_functions() {
    let (sql, ppl) = answers("fn-texts", TEXTS).await;

    insta::assert_snapshot!("string_functions_in_sql", sql);
    insta::assert_snapshot!("string_functions_in_ppl", ppl);
}

#[tokio::test]
async fn parts_and_forms_of_dates() {
    let (sql, ppl) = answers("fn-dates", DATES).await;

    insta::assert_snapshot!("parts_and_forms_of_dates_in_sql", sql);
    insta::assert_snapshot!("parts_and_forms_of_dates_in_ppl", ppl);
}

#[tokio::test]
async fn dates_moved_and_compared() {
    let (sql, ppl) = answers("fn-date-sums", DATE_SUMS).await;

    insta::assert_snapshot!("dates_moved_and_compared_in_sql", sql);
    insta::assert_snapshot!("dates_moved_and_compared_in_ppl", ppl);
}

#[tokio::test]
async fn conditions_casts_and_choices() {
    let (sql, ppl) = answers("fn-choices", CHOICES).await;

    insta::assert_snapshot!("conditions_casts_and_choices_in_sql", sql);
    insta::assert_snapshot!("conditions_casts_and_choices_in_ppl", ppl);
}
/// Expressions that no function or no value fits. PPL's own refusals name the signatures of another engine, so of
/// those only SQL is asked.
#[tokio::test]
async fn expressions_that_cannot_be_computed() {
    let index = values("fn-refused").await;
    let mut refused = Vec::new();

    for expression in [
        "upper(k, k)",
        "length(n)",
        "round(f, 1, 2)",
        "k + 1",
        "nope(k)",
        "date_format(ts)",
        "year(n)",
        "cast(k as nothing)",
        "cast('x' as int)",
        "concat(k, n)",
        "n and b",
        "not n",
        "case when n then 1 end",
        "date_add(ts, 1, 2)",
        "last_day()",
        "extract(NOPE FROM ts)",
        "k > n",
        "substring(k)",
        "if(n, 1, 2)",
    ] {
        let (status, answer) = sql("", &format!("SELECT {expression} FROM {index}")).await;
        let error = &answer["error"];
        refused.push(format!(
            "{expression} | {status} {} | {}",
            error["type"], error["details"]
        ));
    }
    for expression in [
        "week(ts, 9)",
        "date('nope')",
        "timestamp('2024-13-01')",
        "time('25:00:00')",
        "now(1, 2)",
    ] {
        let (status, answer) = ppl(&format!("source={index} | eval x = {expression}")).await;
        let error = &answer["error"];
        refused.push(format!(
            "PPL {expression} | {status} {} | {}",
            error["type"], error["details"]
        ));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(refused.join("\n"));
}

#[tokio::test]
async fn a_statement_without_an_index_computes_one_row() {
    let (status, answer) = sql("", "SELECT 1 + 1 AS two, upper('a'), now() > '2020-01-01'").await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["datarows"], json!([[2, "A", true]]));
    insta::assert_json_snapshot!(answer);
}
