use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::mapping::FieldType;

/// How long a word may be, and two that make a pair: with a space between them, or after a word that is taken out.
#[rstest]
#[case::fits(json!({}), &[MAX_TERM_BYTES], None)]
#[case::word(json!({}), &[MAX_TERM_BYTES + 1], Some("field=\"f\""))]
#[case::not_indexed(json!({"index": false}), &[MAX_TERM_BYTES + 1], None)]
#[case::pair_that_fits(json!({"index_phrases": true}), &[MAX_TERM_BYTES - 2, 1], None)]
#[case::pair(json!({"index_phrases": true}), &[MAX_TERM_BYTES - 1, 1], Some("field=\"f._index_phrase\""))]
#[case::no_pairs(json!({}), &[MAX_TERM_BYTES - 1, 1], None)]
fn terms_have_a_longest_length(
    #[case] mut field: Value,
    #[case] words: &[usize],
    #[case] named: Option<&str>,
) {
    field["type"] = "text".into();
    field["analyzer"] = "pattern".into();
    let mut mappings = Mappings::parse(&json!({"properties": {"f": field}})).unwrap();
    let analyzers = mappings.analyzers.clone();
    mappings.bind(&analyzers).unwrap();
    let Some(FieldType::Text(text)) = crate::fields::lookup(&mappings, "f") else {
        panic!("f is a text field");
    };
    let value: Vec<String> = words.iter().map(|length| "x".repeat(*length)).collect();
    let refused = check(&mappings, "f", text, &value.join(" ")).err();
    assert_eq!(refused.is_some(), named.is_some());
    if let (Some(error), Some(named)) = (refused, named) {
        assert!(error.reason.contains(named), "{}", error.reason);
    }
}

/// How many bytes a keyword may have.
#[rstest]
#[case::fits(json!({"type": "keyword"}), MAX_TERM_BYTES, None)]
#[case::indexed(json!({"type": "keyword"}), MAX_TERM_BYTES + 1, Some("Document contains at least one immense term in field=\"f\""))]
#[case::only_in_a_column(json!({"type": "keyword", "index": false}), MAX_TERM_BYTES + 1, Some("DocValuesField \"f\" is too large, must be <= 32766"))]
#[case::wildcard(json!({"type": "wildcard", "doc_values": true}), MAX_TERM_BYTES + 1, Some("DocValuesField \"f\" is too large, must be <= 32766"))]
#[case::nowhere(json!({"type": "keyword", "index": false, "doc_values": false}), MAX_TERM_BYTES + 1, None)]
#[case::left_out(json!({"type": "keyword", "ignore_above": 100}), MAX_TERM_BYTES + 1, None)]
fn keywords_have_a_longest_length(
    #[case] field: Value,
    #[case] length: usize,
    #[case] why: Option<&str>,
) {
    let mappings = Mappings::parse(&json!({"properties": {"f": field}})).unwrap();
    let refused = check_keyword(&mappings, "f", &"x".repeat(length)).err();
    assert_eq!(refused.is_some(), why.is_some());
    if let (Some(error), Some(why)) = (refused, why) {
        assert!(error.reason.starts_with(why), "{}", error.reason);
    }
}
