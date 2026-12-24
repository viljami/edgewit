use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::aggs::tests::kind_of;

/// The words of each of `texts`, those of one document, that are no copies.
fn fresh(copies: &mut Copies, texts: &[&str]) -> Vec<String> {
    copies.last.clear();
    let words = |text: &&str| {
        let tokens = Analyzer::standard().analyze(text);
        let fresh: Vec<String> = copies
            .fresh(&tokens)
            .map(|token| token.text.clone())
            .collect();
        fresh.join(" ")
    };
    texts.iter().map(words).collect()
}

/// Six words in a row that were there before are left out wherever they stand; five are not. A copy that begins in one
/// value and ends in the next takes the first six words of that one along, as in OpenSearch.
#[rstest]
#[case::a_copy(&["a b c d e f"], &[""])]
#[case::words_around_a_copy(&["x a b c d e f y"], &["x y"])]
#[case::a_longer_copy(&["x b c d e f g h y"], &["x y"])]
#[case::five_words(&["x a b c d e y"], &["x a b c d e y"])]
#[case::other_words_in_between(&["a b c x d e f"], &["a b c x d e f"])]
#[case::over_two_values(&["x a b c", "d e f p q r y"], &["x a b c", "y"])]
#[case::over_two_documents(&["p q r s t u p q r s t u v"], &["p q r s t u v"])]
#[case::few_words(&["a b"], &["a b"])]
fn copies_are_left_out(#[case] texts: &[&str], #[case] expected: &[&str]) {
    let mut copies = Copies::default();
    let first = "a b c d e f g h";
    assert_eq!(fresh(&mut copies, &[first]), [first]);
    assert_eq!(fresh(&mut copies, texts), expected);
}

/// The words of one document are no copies of those of the one before when they only go on.
#[test]
fn each_document_starts_anew() {
    let mut copies = Copies::default();
    fresh(&mut copies, &["a b c d e f"]);
    fresh(&mut copies, &["a b c"]);
    assert_eq!(fresh(&mut copies, &["d e f"]), ["d e f"]);
}

#[rstest]
#[case::a_text(json!({"a": "x"}), "a", &["x"])]
#[case::numbers_and_booleans(json!({"a": [1, 2.5, true, null, "x"]}), "a", &["1", "2.5", "true", "x"])]
#[case::in_objects(json!({"a": [{"b": "x"}, {"c": "y"}, {"b": ["z"]}]}), "a.b", &["x", "z"])]
#[case::a_dotted_name(json!({"a.b": {"c": "x"}}), "a.b.c", &["x"])]
#[case::the_shorter_name(json!({"a": {"b": "x"}, "a.b": "y"}), "a.b", &["x"])]
#[case::null_and_a_dotted_name(json!({"a": null, "a.b": "y"}), "a.b", &["y"])]
#[case::a_field_in_a_text(json!({"a": "x"}), "a.en", &["x"])]
#[case::an_object(json!({"a": {"b": "x"}}), "a", &[])]
#[case::nothing(json!({"a": "x"}), "b", &[])]
fn the_values_at_a_path(#[case] source: Value, #[case] path: &str, #[case] expected: &[&str]) {
    assert_eq!(values(&source, path), expected);
}

#[rstest]
#[case::one(json!("a"), &["a"])]
#[case::several(json!(["a", 1]), &["a", "1"])]
#[case::none(json!([]), &[])]
fn the_fields_with_the_words(#[case] given: Value, #[case] expected: &[&str]) {
    let kind = kind_of(NAME, &json!({"field": "x", "source_fields": given})).unwrap();
    let AggKind::Significant(asked) = kind else {
        panic!("{kind:?}");
    };
    let fields = asked.texts.unwrap().fields.unwrap();
    assert_eq!(fields, expected);
}
