use serde_json::json;

use super::*;

fn query(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn url_numbers_take_the_last_value() {
    let pairs = query(&[("size", "1"), ("size", "5")]);
    assert_eq!(number(&pairs, "size").unwrap(), Some(5));
    assert_eq!(number(&pairs, "from").unwrap(), None);
}

#[test]
fn a_url_number_that_is_not_a_number_is_refused() {
    let error = number(&query(&[("from", "x")]), "from").unwrap_err();
    assert_eq!(error.status(), axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(
        error.cause()["reason"],
        "Failed to parse int parameter [from] with value [x]"
    );
}

#[test]
fn shards_report_every_shard_successful() {
    assert_eq!(
        shards(2),
        json!({"total": 2, "successful": 2, "skipped": 0, "failed": 0})
    );
}
