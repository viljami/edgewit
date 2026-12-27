//! What a query of a query set makes of a template.

use std::collections::BTreeMap;

use edgewit_relevance::queries::Entry;
use rstest::rstest;
use serde_json::{Value, json};

use super::{UNREADABLE, fill};

fn entry(text: &str) -> Entry {
    Entry {
        text: text.to_owned(),
        custom: BTreeMap::from([("brand".to_owned(), "a\"b".to_owned())]),
    }
}

#[rstest]
#[case::a_place(r#"{"query": {"match": {"name": "%queryText%"}}}"#, json!({"match": {"name": "red hat"}}))]
#[case::the_old_place(r#"{"query": {"match": {"name": "%SearchText%"}}}"#, json!({"match": {"name": "red hat"}}))]
#[case::no_place(r#"{"query": {"match_all": {}}, "size": 50}"#, json!({"match_all": {}}))]
#[case::mustache_with_other_fields(
    r#"{"query": {"match": {"name": "{{queryText}} {{brand}}"}}}"#, json!({"match": {"name": "red hat a\"b"}})
)]
fn the_text_of_the_query_goes_into_the_search(#[case] template: &str, #[case] query: Value) {
    assert_eq!(
        fill(template, &entry("red hat"), 3),
        Ok(json!({"query": query, "size": 3}))
    );
}

#[test]
fn a_text_does_not_end_the_string_that_it_is_in() {
    let template = r#"{"query": {"match": {"name": "%queryText%"}}}"#;
    let text = r#"a"}}, "size": 9, "x": {"y": {"z": "\"#;
    let search = fill(template, &entry(text), 3).expect("a search");
    assert_eq!(search["query"]["match"]["name"], text);
}

#[rstest]
#[case::no_json("zz")]
#[case::no_object("[1]")]
fn a_template_that_gives_no_search(#[case] template: &str) {
    assert_eq!(fill(template, &entry("a"), 3), Err(UNREADABLE.to_owned()));
}
