use rstest::rstest;
use serde_json::{Value, json};

use super::Entry;
use crate::{
    error::IndexError,
    search::request::{Missing, SortMode},
    settings::{IndexSettings, Update},
};

fn entries(sort: &Value) -> Result<Vec<Entry>, IndexError> {
    IndexSettings::parse(&json!({ "sort": sort }))?
        .sorted
        .entries()
}

fn entry(field: &str) -> Entry {
    Entry {
        field: field.to_owned(),
        descending: false,
        mode: None,
        missing: Missing::Last,
    }
}

#[rstest]
#[case::nothing(json!({}), vec![])]
#[case::empty(json!({"field": []}), vec![])]
#[case::empty_text(json!({"field": ""}), vec![])]
#[case::one(json!({"field": "n"}), vec![entry("n")])]
#[case::list(json!({"field": ["n", "k"]}), vec![entry("n"), entry("k")])]
#[case::commas(json!({"field": " n , k"}), vec![entry("n"), entry("k")])]
#[case::all(
    json!({"field": ["n", "k"], "order": ["DESC", "asc"], "mode": "max,Min", "missing": ["_first", "_last"]}),
    vec![
        Entry { descending: true, mode: Some(SortMode::Max), missing: Missing::First, ..entry("n") },
        Entry { mode: Some(SortMode::Min), ..entry("k") },
    ]
)]
fn what_the_settings_say(#[case] sort: Value, #[case] expected: Vec<Entry>) {
    assert_eq!(entries(&sort), Ok(expected));
}

/// What OpenSearch 3.10.1 answers.
#[rstest]
#[case::order(json!({"field": "n", "order": "x"}), "Illegal sort order:x")]
#[case::one_order(json!({"field": "n", "order": "asc,x"}), "Illegal sort order:x")]
#[case::average(json!({"field": "n", "mode": "avg"}), "Illegal index sort mode:[AVG], must be one of [MAX, MIN]")]
#[case::mode(json!({"field": "n", "mode": "x"}), "Illegal sort mode: x")]
#[case::value(json!({"field": "n", "missing": "5"}), "Illegal missing value:[5], must be one of [_last, _first]")]
#[case::case(json!({"field": "n", "missing": "_FIRST"}), "Illegal missing value:[_FIRST], must be one of [_last, _first]")]
#[case::no_field(json!({"order": "desc"}), "index.sort.field:[] index.sort.order:[desc], size mismatch")]
#[case::orders(json!({"field": "n", "order": ["asc", "DESC"]}), "index.sort.field:[n] index.sort.order:[asc, desc], size mismatch")]
#[case::modes(json!({"field": ["n", "k"], "mode": "max"}), "index.sort.field:[n, k] index.sort.mode:[MAX], size mismatch")]
#[case::smallest(json!({"mode": "min"}), "index.sort.field:[] index.sort.mode:[MIN], size mismatch")]
#[case::last(json!({"field": ["n", "k"], "missing": ["_last"]}), "index.sort.field:[n, k] index.sort.missing:[_last], size mismatch")]
#[case::first(json!({"missing": ["_first"]}), "index.sort.field:[] index.sort.missing:[_first], size mismatch")]
fn what_is_refused(#[case] sort: Value, #[case] reason: &str) {
    assert_eq!(entries(&sort), Err(IndexError::illegal_argument(reason)));
}

#[test]
fn shown_as_given() {
    let sort = json!({"field": ["n", "k"], "order": "asc,DESC", "mode": ["min", "max"], "missing": "_last,_first"});
    let settings = IndexSettings::parse(&json!({ "index": { "sort": &sort } })).unwrap();
    assert_eq!(settings.sorted.render(), sort);
    let stored = serde_json::to_value(&settings).unwrap();
    let read: IndexSettings = serde_json::from_value(stored).unwrap();
    assert_eq!(read, settings);
}

#[rstest]
#[case::open(
    false,
    "Can't update non dynamic settings [[index.sort.field]] for open indices [[i/u]]"
)]
#[case::closed(true, "final i setting [index.sort.field], not updateable")]
fn it_never_changes(#[case] closed: bool, #[case] reason: &str) {
    let mut settings = IndexSettings::parse(&json!({"sort.field": "n"})).unwrap();
    let before = settings.clone();
    let update = Update::from_body(br#"{"index.sort.field": null}"#).unwrap();
    let mappings = crate::mapping::Mappings::default();
    let error = settings.update(&update, "i", "u", &mappings, closed);
    assert_eq!(error.unwrap_err().reason, reason);
    assert_eq!(settings, before);
}
