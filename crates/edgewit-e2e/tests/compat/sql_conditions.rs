//! Conditions and orders on expressions, in SQL's `WHERE` and `ORDER BY` and in PPL's `where`, as OpenSearch 3.10.1's
//! SQL plugin answers them on the documents of `sql_functions.rs`.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql/basic/>

use reqwest::StatusCode;
use serde_json::Value;

use crate::{
    index::delete_index_quietly,
    sql::sql,
    sql_functions::{ppl, values},
};

/// Conditions that both languages take.
const BOTH: &[&str] = &[
    // Those an index answers.
    "n > f",
    "f < n",
    "2 < n",
    "3 != n",
    "n = 1 + 1",
    "n >= abs(-3)",
    "k = upper('a')",
    "k like 'a%'",
    "t like 'hello a%'",
    "n not in (1, 2)",
    "f not in (1.5, 2.5)",
    "f between 1 and 3",
    "f not between 1 and 3",
    "isnull(f)",
    "isnull(ts) or n = 1",
    "n > 1 and (k = 'a' or f > 5) and not k = 'b'",
    // `NOT` of a value that is missing: true in SQL, no answer in PPL.
    "not n = 1",
    "not f > 2",
    "not (f > 2 or n = 1)",
    "not (f > 2 and n = 1)",
    "not f != 2.5",
    "not f in (1.5)",
    "not (f in (1.5) or n = 3)",
    "not f between 1 and 3",
    "not (f + 1 > 100)",
    "not (f + 1 > 2 or n > 3)",
    "not (f + 1 > 2 and n > 0)",
    // Dates, against texts, dates and times.
    "ts > '2024-01-31 10:15:00'",
    "ts <= '2024-01-31'",
    "ts = '2023-12-31'",
    "ts != '2023-12-31'",
    "ts between '2024-01-01' and '2024-01-31'",
    "ts in ('2024-01-31 10:15:30', '2023-12-31')",
    "ts > '2024-01-31T10:15:00Z'",
    "ts > date('2024-01-01')",
    "ts >= timestamp('2024-01-31 10:15:30')",
    "ts < date_sub(timestamp('2024-02-10 00:00:00'), interval 15 day)",
    "ts > date_add(now(), interval -100 year)",
    "ts between date('2024-01-01') and date('2024-12-31')",
    "time(ts) > time('11:00:00')",
    "date(ts) = date('2024-01-31')",
    // Computed on each document.
    "year(ts) = 2024",
    "year(ts) not in (2023, 2024)",
    "month(ts) != 1",
    "hour(ts) = 12 or f = 0.5",
    "dayname(ts) = 'Sunday' and n > 3",
    "date_format(ts, '%Y-%m') = '2024-01'",
    "n + 1 > 3",
    "n % 2 = 0",
    "n * 2 > 5 and n - 1 < 4",
    "sqrt(n) > 1",
    "f + 1 != 3.5",
    "ifnull(f, 0) = 0",
    "upper(k) = 'A' or n between 2 and 3",
    "length(k) + n > 6",
    "concat(k, 'x') = 'ax'",
    "lower(k) = k",
    "not lower(k) = k",
    "isnull(upper(k))",
    "cast(n as string) = '3'",
    "if(n > 2, 'x', 'y') = 'x'",
    "1 = 1",
    "1 = 2",
    "n > 1 and 1 = 1",
    // Refused.
    "zz = 1",
    "year(zz) = 1",
];

/// Those that only SQL takes, or that the two answer in ways of their own.
const SQL: &[&str] = &[
    "f IS NULL",
    "f IS NOT NULL",
    "upper(k) IS NULL",
    "k NOT LIKE 'a%'",
    "lower(k) NOT LIKE 'a%'",
    "ts = DATE '2023-12-31'",
    "CASE WHEN n > 2 THEN 'x' ELSE 'y' END = 'x'",
    "t = 'hello'",
    "t = 'hello a'",
];
const PPL: &[&str] = &[
    "b",
    "not b",
    "b and n > 1",
    "isnotnull(f)",
    "not isnull(f)",
    "like(lower(k), 'a%')",
    "not like(k, 'a%')",
    "n > 1 xor f > 1",
    "t = 'hello'",
    "t = 'hello a'",
    "t != 'hello a'",
    "t in ('hello a')",
];

const ORDERS: &[&str] = &[
    "abs(n)",
    "abs(n) DESC, n",
    "f + 1, n",
    "f + 1 DESC",
    "f + 1 DESC NULLS FIRST",
    "upper(k), n DESC",
    "length(k) DESC, n",
    "month(ts), k",
    "n % 2, n",
    "if(n > 2, 0, 1), k DESC, n",
    "date(ts) DESC",
    "e.f * 0, e.n DESC",
    "2 DESC",
    "m",
    "abs(n) LIMIT 2",
    "abs(n) LIMIT 2 OFFSET 1",
];

/// The rows `k n` of an answer, or its error.
fn shown((status, answer): &(StatusCode, Value)) -> String {
    if *status != StatusCode::OK {
        let error = &answer["error"];
        let details = error["details"].as_str().unwrap_or_default();
        return format!("{status} {}: {details}", error["type"]);
    }
    let rows = answer["datarows"].as_array().into_iter().flatten();
    let rows: Vec<String> = rows
        .map(|row| format!("{} {}", row[0].as_str().unwrap_or_default(), row[1]))
        .collect();
    rows.join(", ")
}

#[tokio::test]
async fn conditions_on_expressions() {
    let index = values("sql-conditions").await;
    let mut lines = Vec::new();
    for condition in BOTH.iter().chain(SQL) {
        let query = format!("SELECT k, n FROM {index} WHERE {condition}");
        lines.push(format!(
            "SQL {condition} | {}",
            shown(&sql("", &query).await)
        ));
    }
    for condition in BOTH.iter().chain(PPL) {
        // Without a sort the plugin gives the best match first, or no order.
        let query = format!("source={index} | where {condition} | sort k, n | fields k, n");
        lines.push(format!("PPL {condition} | {}", shown(&ppl(&query).await)));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(lines.join("\n"));
}

#[tokio::test]
async fn orders_by_expressions() {
    let index = values("sql-orders").await;
    let mut lines = Vec::new();
    for order in ORDERS {
        let query = format!("SELECT k, n, month(ts) + n AS m FROM {index} AS e ORDER BY {order}");
        lines.push(format!("{order} | {}", shown(&sql("", &query).await)));
    }
    for (what, query) in [
        ("both", "WHERE n * 2 > 2 ORDER BY abs(n) DESC LIMIT 2"),
        ("a field", "WHERE n * 2 > 2 ORDER BY f DESC"),
        ("no order", "WHERE n * 2 > 2 LIMIT 1 OFFSET 1"),
    ] {
        let query = format!("SELECT k, n FROM {index} {query}");
        lines.push(format!("{what} | {}", shown(&sql("", &query).await)));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(lines.join("\n"));
}

/// A field may carry the name or the alias of its index, and a column may be named by its alias or its place.
#[tokio::test]
async fn names_of_fields_and_columns() {
    let index = values("sql-names").await;
    let mut answers = Vec::new();
    for query in [
        "SELECT e.k, e.n FROM {index} e WHERE e.n > 1 ORDER BY e.n",
        "SELECT `e`.`k`, upper(e.k) FROM {index} AS `e` ORDER BY e.n",
        "SELECT {index}.k FROM {index} ORDER BY {index}.n",
        "SELECT k AS z, count(*) AS c FROM {index} GROUP BY z ORDER BY z",
        "SELECT k, count(*) FROM {index} GROUP BY 1 ORDER BY 2 DESC, 1",
        "SELECT e.k, max(n) FROM {index} e GROUP BY e.k ORDER BY e.k",
        "SELECT DISTINCT k, b FROM {index} ORDER BY k",
    ] {
        let (status, answer) = sql("", &query.replace("{index}", &index)).await;
        assert_eq!(status, StatusCode::OK, "{query}: {answer}");
        let answer = answer.to_string().replace(&index, "{index}");
        answers.push(format!("{query}\n{answer}"));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(answers.join("\n"));
}
