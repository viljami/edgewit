//! `_plugins/_ppl`, as OpenSearch 3.10.1's SQL plugin answers PPL: `source`, `where`, `fields`, `sort`, `head`,
//! `rename` and `stats`, their PPL types, and the errors.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/ppl/index/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{call::call, index::delete_index_quietly, sql::people};

async fn ppl(query: &str) -> (StatusCode, Value) {
    let body = json!({"query": query}).to_string();
    call("POST", "/_plugins/_ppl", Some(&body)).await
}

#[tokio::test]
async fn a_source_answers_every_top_level_field_in_ppl_types() {
    let index = people("ppl").await;

    let all = ppl(&format!("source={index} | where k = 'a'")).await;
    delete_index_quietly(&index).await;

    assert_eq!(
        all.1,
        json!({
            "schema": [
                {"name": "b", "type": "boolean"}, {"name": "d", "type": "double"}, {"name": "t", "type": "string"},
                {"name": "f", "type": "float"}, {"name": "i", "type": "int"}, {"name": "k", "type": "string"},
                {"name": "n", "type": "bigint"}, {"name": "o", "type": "struct"}, {"name": "ts", "type": "timestamp"},
            ],
            "datarows": [[true, 1.5, "quick fox", 2.5, 1, "a", 5, {"x": "p"}, "2024-01-02 03:04:05.12"]],
            "total": 1, "size": 1,
        })
    );
}

#[tokio::test]
async fn commands_pick_filter_order_group_and_rename_the_rows() {
    let index = people("ppl-commands").await;

    let cases = [
        (
            format!("source={index} | where n > 0 | fields k, n | sort - n | head 1"),
            json!([["b", 7]]),
        ),
        (
            format!("source={index} | fields k | head 2 from 1"),
            json!([["b"], ["c"]]),
        ),
        (
            format!("source={index} | where k = 'a' or isnull(n) | fields k"),
            json!([["a"], ["c"]]),
        ),
        (
            format!("source={index} | where like(k, 'A%') or k in ('c') | sort - k | fields k"),
            json!([["c"], ["a"]]),
        ),
        (
            format!("source={index} | sort n | rename k as key | fields key, o.x"),
            json!([["c", null], ["x,y \"q\"", null], ["a", "p"], ["b", null]]),
        ),
        (
            format!("source={index} | stats count() as c, avg(n), sum(f) by b"),
            json!([
                [2, -3.0, 0.0, null],
                [1, 7.0, 0.0, false],
                [1, 5.0, 2.5, true]
            ]),
        ),
        (
            format!("source={index} | where n > 0 | stats count() as c by k | sort - k | head 1"),
            json!([[1, "b"]]),
        ),
        (
            format!("source={index} | fields - t, o, ts | head 1"),
            json!([[true, 1.5, 2.5, 1, "a", 5, "p"]]),
        ),
    ];
    let mut answers = Vec::new();
    for (query, _) in &cases {
        let (status, body) = ppl(query).await;
        assert_eq!(status, StatusCode::OK, "{query}: {body}");
        answers.push(body["datarows"].clone());
    }
    let missing = ppl(&format!("source={index} | fields k | where n > 0")).await;
    let bad = ppl(&format!("source={index} | bogus")).await;
    delete_index_quietly(&index).await;

    let expected: Vec<Value> = cases.into_iter().map(|(_, rows)| rows).collect();
    assert_eq!(answers, expected);
    assert_eq!(missing.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        (&missing.1["error"]["type"], &missing.1["error"]["reason"]),
        (
            &json!("IllegalArgumentException"),
            &json!("Field [n] not found.")
        )
    );
    assert_eq!(bad.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        (&bad.1["error"]["type"], &bad.1["error"]["reason"]),
        (&json!("SyntaxCheckException"), &json!("Invalid Query"))
    );
}

/// A `where` of a hundred `or`s still runs: a long chain of conditions is no deeper a query.
#[tokio::test]
async fn long_chains_of_conditions_pick_the_rows() {
    let index = people("ppl-chains").await;
    let ors = (0..100)
        .map(|n| format!("n = {n}"))
        .collect::<Vec<_>>()
        .join(" or ");
    let answer = ppl(&format!("source={index} | where {ors} | sort k | fields k")).await;
    delete_index_quietly(&index).await;
    assert_eq!(answer.0, StatusCode::OK, "{}", answer.1);
    assert_eq!(answer.1["datarows"], json!([["a"], ["b"]]));
}
