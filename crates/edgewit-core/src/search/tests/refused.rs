//! Queries that OpenSearch 3.10.1 refuses, with its whole error as `_validate/query?explain=true` shows it. The compat
//! test `refused_queries` holds OpenSearch and Edgewit against the same list.

use rstest::rstest;
use serde::Deserialize;

use super::{super::validate, *};

#[derive(Deserialize)]
struct Refusals {
    mappings: Value,
    /// A body and its error.
    refused: Vec<(String, String)>,
}

/// The error of `body` on `targets`.
fn error(targets: &[Target], body: &str) -> String {
    let query = request::body(body.as_bytes()).and_then(|node| request::count(node.as_ref()));
    let query = match query {
        Ok(query) => query,
        Err(error) => return validate::unparsed(error),
    };
    let checked = validate::validate(targets, &query, &Filters::default(), false).remove(0);
    checked.result.map_or_else(
        |error| error.detailed(),
        |shown| format!("no error: {shown}"),
    )
}

#[test]
fn errors_have_every_cause() {
    let list: Refusals = serde_json::from_str(include_str!("refused.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&list.mappings).unwrap();
    engine.catalog().create(meta).unwrap();
    let targets = engine.targets("items").unwrap();

    let others: Vec<String> = list
        .refused
        .iter()
        .map(|(body, expected)| (body, expected, error(&targets, body)))
        .filter(|(_, expected, shown)| *expected != shown)
        .map(|(body, expected, shown)| format!("{body}\n  {expected}\n  {shown}"))
        .collect();

    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// The line and column of an error, where OpenSearch 3.10.1 has it.
#[rstest]
#[case::lists_in_dis_max(r#"{"dis_max":{"queries":[["a"]]}}"#, (1, 33))]
#[case::empty_list_in_dis_max(r#"{"dis_max":{"queries":[[]]}}"#, (1, 33))]
#[case::later_list_in_dis_max(r#"{"dis_max":{"queries":[{"match_all":{}},[]]}}"#, (1, 51))]
#[case::no_query_in_dis_max(r#"{"dis_max":{"queries":[]}}"#, (1, 33))]
#[case::range(r#"{"range":{"n":["a"]}}"#, (1, 25))]
#[case::range_of_a_number(r#"{"range":{"n":3}}"#, (1, 24))]
#[case::nested(r#"{"nested":{"path":"ne","query":["a"]}}"#, (1, 42))]
#[case::nested_number(r#"{"nested":{"path":"ne","query":3}}"#, (1, 41))]
#[case::has_child(r#"{"has_child":{"type":"c","query":["a"]}}"#, (1, 44))]
#[case::terms(r#"{"terms":{"k":["b",["a"]]}}"#, (1, 34))]
#[case::terms_first(r#"{"terms":{"k":[["a"],"b"]}}"#, (1, 31))]
fn errors_have_their_place(#[case] query: &str, #[case] expected: (usize, usize)) {
    let body = format!(r#"{{"query":{query}}}"#);
    let node = request::body(body.as_bytes()).unwrap();
    let error = request::count(node.as_ref()).unwrap_err();
    let place = error.detail.unwrap().position.unwrap();
    assert_eq!((place.line, place.col), expected);
}
