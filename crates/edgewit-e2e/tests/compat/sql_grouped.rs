//! `_plugins/_sql` with `GROUP BY`, aggregates and `HAVING`, and `SHOW TABLES` and `DESCRIBE`, as OpenSearch
//! 3.10.1's SQL plugin answers them.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql/aggregations/>
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql/metadata/>

use serde_json::{Value, json};

use crate::{
    index::delete_index_quietly,
    sql::{people, rows, sql},
};

#[tokio::test]
async fn group_by_answers_one_row_per_group_missing_first() {
    let index = people("sql-group").await;

    let grouped = sql(
        "",
        &format!("SELECT k, n, count(*), sum(n), avg(n), max(ts) FROM {index} GROUP BY k"),
    )
    .await;
    let cases = [
        (
            format!("SELECT o.x, b, count(*) FROM {index} GROUP BY o.x, b"),
            json!([[null, null, 2], [null, false, 1], ["p", true, 1]]),
        ),
        (
            format!(
                "SELECT k, count(*) AS c FROM {index} WHERE n > 0 GROUP BY k HAVING c >= 1 \
                 ORDER BY sum(n) DESC, k LIMIT 1"
            ),
            json!([["b", 1]]),
        ),
        (
            format!(
                "SELECT count(*), count(DISTINCT k), sum(i), sum(f), avg(d), min(ts) FROM {index}"
            ),
            json!([[4, 4, 3, 2.5, 2.0, "2024-01-02 03:04:05.12"]]),
        ),
        (
            format!("SELECT count(*) FROM {index} WHERE n > 100"),
            json!([[0]]),
        ),
        (
            format!("SELECT k, count(*) FROM {index} WHERE n > 100 GROUP BY k"),
            json!([]),
        ),
    ];
    let mut answers = Vec::new();
    for (statement, _) in &cases {
        answers.push(rows(&sql("", statement).await));
    }
    delete_index_quietly(&index).await;

    assert_eq!(
        grouped.1,
        json!({
            "schema": [
                {"name": "k", "type": "keyword"}, {"name": "n", "type": "long"},
                {"name": "count(*)", "type": "long"}, {"name": "sum(n)", "type": "long"},
                {"name": "avg(n)", "type": "double"}, {"name": "max(ts)", "type": "timestamp"},
            ],
            "datarows": [
                ["a", null, 1, 5, 5.0, "2024-01-02 03:04:05.12"],
                ["b", null, 1, 7, 7.0, "2024-02-02 00:00:00"],
                ["c", null, 1, 0, null, null],
                ["x,y \"q\"", null, 1, -3, -3.0, null],
            ],
            "total": 4, "size": 4, "status": 200,
        })
    );
    let expected: Vec<Value> = cases.into_iter().map(|(_, rows)| rows).collect();
    assert_eq!(answers, expected);
}

/// The rows without their first column, the cluster's name.
fn without_cluster(rows: &Value) -> Vec<Value> {
    rows.as_array()
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    Value::Array(
                        row.as_array()
                            .map(|row| row[1..].to_vec())
                            .unwrap_or_default(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn show_tables_and_describe_list_indices_and_fields() {
    let index = people("sql-catalog").await;
    let prefix = index.trim_end_matches(|c: char| c != '-');

    let tables = sql("", &format!("SHOW TABLES LIKE {prefix}%")).await;
    let all = sql("", &format!("DESCRIBE TABLES LIKE {index}")).await;
    let some = sql("", &format!("DESCRIBE TABLES LIKE {index} COLUMNS LIKE o%")).await;
    let refused = sql("", "SHOW TABLES").await;
    delete_index_quietly(&index).await;

    assert_eq!(
        without_cluster(&rows(&tables)),
        [json!([
            null,
            index,
            "BASE TABLE",
            null,
            null,
            null,
            null,
            null,
            null
        ])]
    );
    let field = |name: &str, kind: &str, position: u64| {
        json!([
            null, index, name, null, kind, null, null, null, 10, 2, null, null, null, null, null,
            position, "", null, null, null, null, "NO", ""
        ])
    };
    assert_eq!(
        without_cluster(&rows(&all)),
        [
            field("b", "boolean", 1),
            field("d", "double", 2),
            field("t", "text", 3),
            field("f", "float", 4),
            field("o.x", "keyword", 5),
            field("i", "integer", 6),
            field("k", "keyword", 7),
            field("n", "long", 8),
            field("o", "object", 9),
            field("ts", "date", 10),
        ]
    );
    assert_eq!(
        without_cluster(&rows(&some)),
        [field("o.x", "keyword", 1), field("o", "object", 2)]
    );
    assert_eq!(
        refused.1,
        json!({"error": {
            "reason": "Invalid SQL query",
            "details": "Expected syntax example: 'SHOW TABLES LIKE <table pattern>'",
            "type": "IllegalArgumentException",
        }, "status": 400})
    );
}
