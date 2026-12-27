use rstest::rstest;
use serde_json::{Value, json};

use super::Entry;

fn parse(query: &Value) -> Result<Entry, String> {
    Entry::parse(query.as_object().expect("an object"))
}

#[test]
fn a_query_with_more_than_its_text() {
    let query = json!({"queryText": "blue ä", "answer": "x", "n": 5, "none": null, "empty": ""});
    let entry = parse(&query).expect("a query");
    let stored =
        json!({"queryText": "blue ä", "customFields": {"answer": "x", "empty": "", "n": "5"}});
    assert_eq!(entry.stored(), stored);
    assert_eq!(Entry::all(&json!({"querySetQueries": [stored]})), [entry]);
}

#[rstest]
#[case::no_text(json!({"x": 1}), "queryText is required")]
#[case::null(json!({"queryText": null}), "queryText is required")]
#[case::empty(json!({"queryText": ""}), "Invalid queryText: Text cannot be empty")]
#[case::field(json!({"queryText": "a", " b": 1}), "Invalid field name ' b': Key cannot have leading or trailing whitespace")]
#[case::value(
    json!({"queryText": "a", "b": "<"}),
    "Invalid value for field 'b': Text contains invalid characters (quotes, backslashes, or HTML tags are not allowed)"
)]
fn a_query_that_is_refused(#[case] query: Value, #[case] why: &str) {
    assert_eq!(parse(&query), Err(why.to_owned()));
}

#[test]
fn a_query_set_without_queries_has_none() {
    assert_eq!(Entry::all(&json!({})), []);
    let text = Entry::of("a".into());
    assert_eq!(
        Entry::all(&json!({"querySetQueries": [{"queryText": "a"}, {}]})),
        [text]
    );
}

#[rstest]
#[case::only_text(json!({"queryText": "a"}), "a")]
#[case::fields(json!({"queryText": "a", "n": 5, "b": "x"}), r#"a#{"b":"x","n":"5"}"#)]
fn a_judgment_names_a_query(#[case] query: Value, #[case] key: &str) {
    let entry = parse(&query).expect("a query");
    assert_eq!(entry.key(), key);
    assert_eq!(Entry::of_key(key), entry);
}

#[rstest]
#[case::a_language("What is C#?")]
#[case::a_number("a#1")]
fn a_query_with_a_hash_is_text(#[case] key: &str) {
    assert_eq!(Entry::of_key(key), Entry::of(key.into()));
}
