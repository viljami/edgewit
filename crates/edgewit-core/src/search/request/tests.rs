use rstest::rstest;

use super::*;
use crate::error::ErrorKind;

fn parsed(text: &str) -> Result<SearchRequest, IndexError> {
    let node = body(text.as_bytes()).unwrap();
    search(node.as_ref(), None, None)
}

#[test]
fn an_empty_body_is_match_all_with_ten_hits() {
    assert_eq!(body(b"  ").unwrap(), None);
    let request = search(None, None, None).unwrap();
    assert_eq!(request.query, Query::MatchAll { boost: 1.0 });
    assert_eq!((request.from, request.size), (0, 10));
    assert_eq!(request.track_total_hits, Some(10_000));
}

#[test]
fn the_body_overrides_url_paging() {
    let node = body(br#"{"size": 3}"#).unwrap();
    let request = search(node.as_ref(), Some(4), Some(7)).unwrap();
    assert_eq!((request.from, request.size), (4, 3));
}

#[test]
fn sort_accepts_names_and_objects() {
    let request =
        parsed(r#"{"sort": ["k", {"n": {"order": "desc", "missing": "_first"}}, {"at": "desc"}]}"#)
            .unwrap();
    let specs: Vec<_> = request
        .sort
        .iter()
        .map(|spec| (spec.field.as_str(), spec.descending, spec.missing_first))
        .collect();
    assert_eq!(
        specs,
        [("k", false, false), ("n", true, true), ("at", true, false)]
    );
}

#[rstest]
#[case::not_json(
    "{not json",
    ErrorKind::JsonParseException,
    "failed to parse the request body"
)]
#[case::unknown_key(
    r#"{"nope": 1}"#,
    ErrorKind::ParsingException,
    "Unknown key for a VALUE_NUMBER in [nope]."
)]
#[case::negative_size(
    r#"{"size": -1}"#,
    ErrorKind::IllegalArgumentException,
    "[size] parameter cannot be negative, found [-1]"
)]
#[case::bad_order(
    r#"{"sort": [{"n": "up"}]}"#,
    ErrorKind::IllegalArgumentException,
    "No enum constant org.opensearch.search.sort.SortOrder.UP"
)]
fn bad_bodies_are_refused(#[case] text: &str, #[case] kind: ErrorKind, #[case] reason: &str) {
    let error = body(text.as_bytes())
        .and_then(|node| search(node.as_ref(), None, None))
        .unwrap_err();
    assert_eq!(error.kind, kind);
    assert!(error.reason.starts_with(reason), "{}", error.reason);
}

#[test]
fn count_takes_only_a_query() {
    let node = body(br#"{"query": {"match_all": {}}, "size": 1}"#).unwrap();
    let error = count(node.as_ref()).unwrap_err();
    assert_eq!(error.reason, "request does not support [size]");
}
