//! Expressions in `_plugins/_sql` and `_plugins/_ppl`, as OpenSearch 3.10.1's SQL plugin answers them: SQL's
//! function and arithmetic columns, PPL's `eval`, and PPL's `dedup`, `top` and `rare`.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/functions/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::delete_index_quietly,
    sql::{people, rows, sql},
};

async fn ppl(query: &str) -> (StatusCode, Value) {
    let body = json!({"query": query}).to_string();
    call("POST", "/_plugins/_ppl", Some(&body)).await
}

#[tokio::test]
async fn sql_columns_compute_values_named_as_written() {
    let index = people("sql-fn").await;

    let answer = sql(
        "",
        &format!(
            "SELECT upper(k), length(k), abs(n), n + 1 AS m, n / 2, d / 2, n % 3, concat(k, \"x\") \
             FROM {index} ORDER BY k"
        ),
    )
    .await;
    let wrong = sql("", &format!("SELECT length(n) FROM {index}")).await;
    delete_index_quietly(&index).await;

    assert_eq!(
        answer.1["schema"],
        json!([
            {"name": "upper(k)", "type": "keyword"},
            {"name": "length(k)", "type": "integer"},
            {"name": "abs(n)", "type": "long"},
            {"name": "n + 1", "alias": "m", "type": "long"},
            {"name": "n / 2", "type": "long"},
            {"name": "d / 2", "type": "double"},
            {"name": "n % 3", "type": "long"},
            {"name": "concat(k, \"x\")", "type": "keyword"},
        ])
    );
    assert_eq!(
        rows(&answer),
        json!([
            ["A", 1, 5, 6, 2, 0.75, 2, "ax"],
            ["B", 1, 7, 8, 3, 1.25, 1, "bx"],
            ["C", 1, null, null, null, null, null, "cx"],
            ["X,Y \"Q\"", 7, 3, -2, -1, null, 0, "x,y \"q\"x"],
        ])
    );
    assert_eq!(wrong.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        wrong.1["error"]["details"],
        json!("length function expected {[STRING]}, but got [LONG]")
    );
}

#[tokio::test]
async fn ppl_evaluates_dedups_and_counts() {
    let index = people("ppl-fn").await;

    let cases = [
        (
            format!(
                "source={index} | eval m = n + 1, u = upper(k) | where m > 5 | sort - m | fields k, m, u"
            ),
            json!([["b", 8, "B"], ["a", 6, "A"]]),
        ),
        (
            format!(
                "source={index} | eval s = if(n > 0, 'pos', 'neg'), r = round(d) | sort k | fields s, r"
            ),
            json!([["pos", 2.0], ["pos", 3.0], ["neg", null], ["neg", null]]),
        ),
        (
            format!("source={index} | dedup b | fields k, b"),
            json!([["b", false], ["a", true]]),
        ),
        (
            format!("source={index} | top 1 k by b"),
            json!([[null, "c", 1], [false, "b", 1], [true, "a", 1]]),
        ),
        (
            format!("source={index} | rare b"),
            json!([[false, 1], [true, 1], [null, 2]]),
        ),
    ];
    let mut answers = Vec::new();
    for (query, _) in &cases {
        let (status, body) = ppl(query).await;
        assert_eq!(status, StatusCode::OK, "{query}: {body}");
        answers.push(body["datarows"].clone());
    }
    let schema = ppl(&format!(
        "source={index} | eval m = n + i, l = length(k) | fields m, l"
    ))
    .await;
    delete_index_quietly(&index).await;

    let expected: Vec<Value> = cases.into_iter().map(|(_, rows)| rows).collect();
    assert_eq!(answers, expected);
    assert_eq!(
        schema.1["schema"],
        json!([{"name": "m", "type": "bigint"}, {"name": "l", "type": "int"}])
    );
}
