use rstest::rstest;
use serde_json::json;

use super::*;

fn query(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn a_number_is_the_last_value() {
    let pairs = query(&[("size", "1"), ("size", "-5")]);
    assert_eq!(int(&pairs, "size").unwrap(), Some(-5));
    assert_eq!(int(&pairs, "from").unwrap(), None);
}

#[rstest]
#[case::text("x")]
#[case::empty("")]
#[case::past_an_int("2147483648")]
fn a_number_that_is_no_int_is_refused(#[case] value: &str) {
    let error = int(&query(&[("from", value)]), "from").unwrap_err();
    assert_eq!(error.status(), axum::http::StatusCode::BAD_REQUEST);
    let shown = error.body();
    assert_eq!(
        shown["error"]["reason"],
        format!("Failed to parse int parameter [from] with value [{value}]")
    );
    assert_eq!(
        shown["error"]["caused_by"],
        json!({"type": "number_format_exception", "reason": format!("For input string: \"{value}\"")})
    );
}
