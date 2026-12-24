//! `_plugins/_sql` with `fetch_size`: pages behind a cursor, the last page without one, `_plugins/_sql/close`, and
//! the errors, as OpenSearch 3.10.1's SQL plugin answers them.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql-ppl-api/#paginating-results>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::delete_index_quietly,
    sql::{people, sql},
};

async fn page(cursor: &Value) -> (StatusCode, Value) {
    let body = json!({"cursor": cursor}).to_string();
    call("POST", "/_plugins/_sql", Some(&body)).await
}

fn without_cursor(answer: &Value) -> Value {
    let mut shown = answer.clone();
    if let Some(object) = shown.as_object_mut() {
        object.remove("cursor");
    }
    shown
}

#[tokio::test]
async fn fetch_size_pages_rows_until_a_short_page() {
    let index = people("sql-cursor").await;
    let body =
        json!({"query": format!("SELECT k FROM {index} ORDER BY k"), "fetch_size": 3}).to_string();

    let (_, first) = call("POST", "/_plugins/_sql", Some(&body)).await;
    let (_, second) = page(&first["cursor"]).await;
    let (status, again) = page(&first["cursor"]).await;
    delete_index_quietly(&index).await;

    assert_eq!(
        without_cursor(&first),
        json!({"schema": [{"name": "k", "type": "keyword"}], "datarows": [["a"], ["b"], ["c"]],
               "total": 3, "size": 3, "status": 200})
    );
    assert!(
        first["cursor"]
            .as_str()
            .is_some_and(|cursor| cursor.starts_with("n:")),
        "{first}"
    );
    assert_eq!(
        second,
        json!({"schema": [{"name": "k", "type": "keyword"}], "datarows": [["x,y \"q\""]],
               "total": 1, "size": 1, "status": 200})
    );
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(again["error"]["type"], "SearchPhaseExecutionException");
}

#[tokio::test]
async fn a_limit_counts_all_its_rows_and_later_pages_answer_only_rows() {
    let index = people("sql-cursor-limit").await;
    let body =
        json!({"query": format!("SELECT k FROM {index} ORDER BY k LIMIT 3"), "fetch_size": 2})
            .to_string();

    let (_, first) = call("POST", "/_plugins/_sql", Some(&body)).await;
    let (_, second) = page(&first["cursor"]).await;
    delete_index_quietly(&index).await;

    assert_eq!(
        (&first["datarows"], &first["total"]),
        (&json!([["a"], ["b"]]), &json!(3))
    );
    assert_eq!(second, json!({"datarows": [["c"]]}));
}

#[tokio::test]
async fn every_page_shows_the_ids_of_its_documents() {
    let index = people("sql-cursor-ids").await;
    let query = format!("SELECT _id, k FROM {index} ORDER BY k");
    let whole = sql("", &query).await;
    let body = json!({"query": query, "fetch_size": 3}).to_string();
    let (_, first) = call("POST", "/_plugins/_sql", Some(&body)).await;
    let (_, second) = page(&first["cursor"]).await;
    delete_index_quietly(&index).await;

    let rows = |answer: &Value| answer["datarows"].as_array().cloned().unwrap_or_default();
    let paged = [rows(&first), rows(&second)].concat();
    assert_eq!(paged.len(), 4);
    assert_eq!(json!(paged), whole.1["datarows"]);
    assert!(paged.iter().all(|row| row[0].is_string()), "{paged:?}");
}

#[tokio::test]
async fn close_frees_a_cursor_and_bad_cursors_are_refused() {
    let index = people("sql-cursor-close").await;
    let body = json!({"query": format!("SELECT k FROM {index}"), "fetch_size": 2}).to_string();

    let (_, first) = call("POST", "/_plugins/_sql", Some(&body)).await;
    let close = json!({"cursor": first["cursor"]}).to_string();
    let closed = call("POST", "/_plugins/_sql/close", Some(&close)).await;
    let after = page(&first["cursor"]).await;
    let bogus = page(&json!("n:bogus")).await;
    let plain = sql("", &format!("SELECT k FROM {index}")).await;
    let refused = {
        let body = json!({"query": format!("SELECT k FROM {index}"), "fetch_size": -1}).to_string();
        call("POST", "/_plugins/_sql", Some(&body)).await
    };
    delete_index_quietly(&index).await;

    assert_eq!(closed, (StatusCode::OK, json!({"succeeded": true})));
    assert_eq!(after.0, StatusCode::NOT_FOUND);
    assert_eq!(
        bogus,
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error": {"reason": "There was internal problem at backend", "details": "Unsupported cursor",
                             "type": "UnsupportedOperationException"}, "status": 500})
        )
    );
    assert_eq!(plain.0, StatusCode::OK);
    assert_eq!(
        refused,
        (
            StatusCode::BAD_REQUEST,
            json!({"error": {"reason": "Invalid SQL query", "details": "Fetch_size must be greater or equal to 0",
                             "type": "IllegalArgumentException"}, "status": 400})
        )
    );
}
