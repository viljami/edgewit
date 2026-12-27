use rstest::rstest;
use serde_json::Value;

use super::*;

fn read(url: &[(&str, &str)], body: &'static str) -> Result<Value, String> {
    let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
    let query: Vec<_> = url.iter().map(owned).collect();
    let body = apply(&query, Bytes::from_static(body.as_bytes()));
    let body = body.map_err(|error| error.reason().to_owned())?;
    Ok(serde_json::from_slice(&body).unwrap())
}

#[rstest]
#[case::none(&[], json!({"suggest": {"x": 1}}))]
#[case::words(
    &[("suggest_field", "t"), ("suggest_text", "foz"), ("suggest_mode", "ALWAYS"), ("suggest_size", "1")],
    json!({"suggest": {"t": {"text": "foz", "term": {"field": "t", "size": 1, "suggest_mode": "always"}}}})
)]
#[case::of_the_query(
    &[("suggest_field", "t"), ("q", "foz")],
    json!({"suggest": {"t": {"text": "foz", "term": {"field": "t", "size": 5, "suggest_mode": "missing"}}}})
)]
#[case::without_text(
    &[("suggest_field", "t")],
    json!({"suggest": {"t": {"term": {"field": "t", "size": 5, "suggest_mode": "missing"}}}})
)]
fn a_field_has_its_own_suggester(#[case] url: &[(&str, &str)], #[case] expected: Value) {
    assert_eq!(read(url, r#"{"suggest": {"x": 1}}"#), Ok(expected));
}

#[test]
fn the_others_need_a_field() {
    let with_field = [("suggest_field".to_owned(), "t".to_owned())];
    assert_eq!(
        params(&with_field),
        ["suggest_text", "suggest_mode", "suggest_size"]
    );
    assert!(params(&[("suggest_text".to_owned(), "a".to_owned())]).is_empty());
}
