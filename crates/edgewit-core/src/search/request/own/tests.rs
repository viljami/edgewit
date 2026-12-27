use rstest::rstest;

use crate::{error::IndexError, json_tree, search::request::search};

/// Search bodies with OpenSearch 3.10.1's answer: `ok`, or the error with its causes and the places they name. Those that
/// a shard gives start with `shard`. The compat tests ask OpenSearch the same list again.
const KEYS: &str = include_str!("../own.json");

/// The same of queries with a value that does not fit, on a field `t` of text and `n` of whole numbers.
const QUERIES: &str = include_str!("../../query/read.json");

fn told(error: &IndexError) -> String {
    let place = error
        .position()
        .map_or_else(String::new, |pos| format!("@{}:{}", pos.line, pos.col));
    let told = format!("{}{place} {}", error.kind.as_str(), error.reason);
    match error
        .detail
        .as_ref()
        .and_then(|detail| detail.caused_by.as_ref())
    {
        Some(cause) => format!("{told} <- {}", self::told(cause)),
        None => told,
    }
}

#[rstest]
#[case::keys(KEYS)]
#[case::queries(QUERIES)]
fn a_body_is_read_as_listed(#[case] list: &str) {
    let list: Vec<[String; 2]> = serde_json::from_str(list).unwrap();
    let mut others = Vec::new();
    for [body, expected] in &list {
        let node = json_tree::parse(body).unwrap();
        let found =
            search(Some(&node), None, None).map_or_else(|error| told(&error), |_| "ok".into());
        let read = if expected.starts_with("shard ") {
            "ok"
        } else {
            expected
        };
        if found != read {
            others.push(format!("{body}\n  {read}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// Where Edgewit has another answer than OpenSearch.
#[rstest]
#[case::hits(
    r#"{"track_total_hits": -2}"#,
    "[track_total_hits] parameter must be positive or equals to -1, got -2"
)]
#[case::derived(
    r#"{"derived": {"a": {"type": "long"}}}"#,
    "[derived] is not supported: Edgewit runs no scripts"
)]
#[case::verbose(
    r#"{"verbose_pipeline": true}"#,
    "Unknown key for a VALUE_BOOLEAN in [verbose_pipeline]."
)]
fn it_is_refused(#[case] body: &str, #[case] reason: &str) {
    let refused = search(Some(&json_tree::parse(body).unwrap()), None, None).unwrap_err();
    assert_eq!(refused.reason, reason);
}

#[rstest]
#[case::cut(r#"{"size": 2.9, "from": "1.9"}"#, 1, 2, Some(10_000))]
#[case::text(
    r#"{"size": " 2 ", "from": "NaN", "track_total_hits": "5"}"#,
    0,
    2,
    Some(5)
)]
#[case::all(r#"{"track_total_hits": "true"}"#, 0, 10, Some(u64::MAX))]
#[case::none(r#"{"track_total_hits": -1}"#, 0, 10, None)]
#[case::off(r#"{"track_total_hits": "false"}"#, 0, 10, None)]
fn numbers_are_cut(
    #[case] body: &str,
    #[case] from: u64,
    #[case] size: u64,
    #[case] tracked: Option<u64>,
) {
    let read = search(Some(&json_tree::parse(body).unwrap()), None, None).unwrap();
    assert_eq!(
        (read.from, read.size, read.track_total_hits),
        (from, size, tracked)
    );
}

#[rstest]
#[case::on(
    r#"{"version": "true", "seq_no_primary_term": true, "track_scores": "true"}"#,
    true
)]
#[case::off(
    r#"{"version": "", "seq_no_primary_term": "false", "track_scores": false}"#,
    false
)]
fn flags_are_read_from_texts(#[case] body: &str, #[case] flag: bool) {
    let read = search(Some(&json_tree::parse(body).unwrap()), None, None).unwrap();
    assert_eq!(read.hit_meta.version, flag);
    assert_eq!(read.hit_meta.seq_no_primary_term, flag);
    assert_eq!(read.track_scores, flag);
}

#[test]
fn no_aggregations_are_no_part_of_the_answer() {
    let read = search(
        Some(&json_tree::parse(r#"{"aggs": {}}"#).unwrap()),
        None,
        None,
    )
    .unwrap();
    assert!(read.aggs.is_none());
}
