//! What an item of `fields` and `docvalue_fields` may be, against what OpenSearch 3.10.1 answered. The compat test
//! (`field_items.rs`) asks it the same list again.

use serde_json::Value;

use super::{FieldSpec, parse};
use crate::{error::IndexError, json_tree, search::request};

/// Bodies of searches, each with `ok` or its error.
const LIST: &str = include_str!("items.json");

fn told(error: &IndexError) -> String {
    let place = error
        .position()
        .map(|pos| format!("@{}:{}", pos.line, pos.col));
    let mut told = format!(
        "{}{} {}",
        error.kind.as_str(),
        place.unwrap_or_default(),
        error.reason
    );
    if let Some(cause) = error
        .detail
        .as_ref()
        .and_then(|detail| detail.caused_by.as_ref())
    {
        told = format!("{told} <- {}", self::told(cause));
    }
    told
}

#[test]
fn the_answers_of_opensearch() {
    let list: Vec<[String; 2]> = serde_json::from_str(LIST).unwrap();
    let mut others = Vec::new();
    for [body, expected] in &list {
        let node = json_tree::parse(body).unwrap();
        let read = request::search(Some(&node), None, None);
        let found = read.map_or_else(|error| told(&error), |_| "ok".to_owned());
        if found != *expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// The fields and formats that `list` asks for.
fn read(list: &Value) -> Vec<(String, Option<String>)> {
    let body = json_tree::parse(&serde_json::json!({ "fields": list }).to_string()).unwrap();
    let specs = parse(&body.fields().unwrap()[0]).unwrap();
    let pair = |FieldSpec { field, format }| (field, format);
    specs.into_iter().map(pair).collect()
}

#[test]
fn items_name_fields() {
    let list = serde_json::json!([
        "a*",
        5,
        true,
        null,
        {"field": "b", "format": "0.0"},
        {"field": "c", "format": "use_field_mapping", "include_unmapped": true},
        {"format": null, "field": "d"},
    ]);
    let named = |field: &str, format: Option<&str>| (field.to_owned(), format.map(str::to_owned));
    let expected = [
        named("a*", None),
        named("5", None),
        named("true", None),
        named("b", Some("0.0")),
        named("c", None),
        named("d", None),
    ];
    assert_eq!(read(&list), expected);
}
