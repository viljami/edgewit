//! Queries that OpenSearch 3.10.1 refuses, with its whole error as `_validate/query?explain=true` shows it. The compat
//! test `refused_queries` holds OpenSearch and Edgewit against the same list.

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
