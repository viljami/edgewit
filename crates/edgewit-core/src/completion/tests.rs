use rstest::rstest;
use serde_json::{Value, json};

use super::{Entry, Reads, check, contexts::Contexts, forms, kept, start, terms};
use crate::{
    analysis::Analyzer,
    mapping::{CompletionField, FieldType, Mappings},
};

fn field(params: &Value) -> CompletionField {
    let mut field = json!({"type": "completion"});
    for (name, value) in params.as_object().unwrap() {
        field[name] = value.clone();
    }
    let mut mappings = Mappings::parse(&json!({"properties": {"s": field}})).unwrap();
    mappings.bind(&mappings.analyzers.clone()).unwrap();
    match mappings.properties.remove("s") {
        Some(FieldType::Completion(field)) => field,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_term_has_the_words_the_weight_and_the_text() {
    let value = json!(["Nobel Prize", {"input": ["A b"], "weight": 2_147_483_647}]);

    let (terms, blank) = terms(&field(&json!({})), &value, &Contexts::new());

    assert_eq!(
        terms,
        [
            "nobel\u{1f}prize\u{0}00000001Nobel Prize",
            "a\u{1f}b\u{0}7fffffffA b"
        ]
    );
    assert!(!blank);
    let entry = Entry {
        context: None,
        form: "a\u{1f}b",
        weight: 2_147_483_647,
        text: "A b",
    };
    assert_eq!(Entry::read(&terms[1], false), Some(entry));
    assert!(terms[1].starts_with(&start("a\u{1f}b")));
}

/// `exists` finds a value without texts, and no search completes it.
#[rstest]
#[case::no_texts(json!({"weight": 3}), false)]
#[case::blank(json!(" \t"), true)]
#[case::no_words(json!("42"), false)]
fn a_value_without_words_has_the_empty_term(#[case] value: Value, #[case] is_blank: bool) {
    let found = terms(&field(&json!({})), &value, &Contexts::new());

    assert_eq!(found, (vec![String::new()], is_blank));
    assert_eq!(Entry::read("", false), None);
}

#[rstest]
#[case::shorter("abc", 4, Some("abc"))]
#[case::as_long("abcd", 4, Some("abcd"))]
#[case::longer("abcde", 4, Some("abcd"))]
#[case::two_units("abc\u{1d4b3}d", 4, Some("abc\u{1d4b3}"))]
#[case::blank("  ", 4, None)]
fn the_first_letters_are_kept(
    #[case] text: &str,
    #[case] most: usize,
    #[case] expected: Option<&str>,
) {
    assert_eq!(kept(text, most), expected);
}

/// Only what is kept of a text is looked at.
#[test]
fn a_reserved_character_is_refused_where_it_is_kept() {
    let field = field(&json!({"max_input_length": 5}));

    let refused = check(&field, "s", &json!("\u{1d4b3}ab\u{1f}")).unwrap_err();
    let cause = refused.detail.unwrap().caused_by.unwrap().reason;

    assert_eq!(
        cause,
        "Illegal input [\u{1d4b3}ab\u{1f}] UTF-16 codepoint [0x1f] at position 4 is a reserved character"
    );
    assert!(check(&field, "s", &json!("abcde\u{1f}")).is_ok());
}

#[rstest]
#[case::kept_apart(true, true, &["\u{1f}x\u{1f}\u{1f}b"])]
#[case::in_one(false, true, &["xb"])]
#[case::no_gaps(true, false, &["x\u{1f}b"])]
fn words_on_a_line(#[case] separators: bool, #[case] gaps: bool, #[case] expected: &[&str]) {
    let analyzer = Analyzer::named("stop").unwrap();

    assert_eq!(
        forms(&analyzer, Reads { separators, gaps }, "the X of B"),
        expected
    );
}

/// A word left out at the end leaves its place too, and only such words leave nothing.
#[rstest]
#[case::at_the_end("X of", &["x\u{1f}"])]
#[case::two_at_the_end("X of the", &["x\u{1f}\u{1f}"])]
#[case::nothing_else("of the", &[])]
fn places_after_the_words(#[case] text: &str, #[case] expected: &[&str]) {
    let analyzer = Analyzer::named("stop").unwrap();
    let reads = Reads {
        separators: true,
        gaps: true,
    };

    assert_eq!(forms(&analyzer, reads, text), expected);
}

/// Each context of a text makes a term of its own. Those of the document count once.
#[test]
fn a_term_starts_with_its_context() {
    let contexts =
        json!([{"name": "c", "type": "category"}, {"name": "g", "type": "geo", "precision": 2}]);
    let field = field(&json!({"contexts": contexts}));
    let value = json!({"input": "ab", "contexts": {"c": ["x", 5], "g": "u4pruy"}});
    let of_document = Contexts::from([(0, "x".to_owned()), (0, "\0".to_owned())]);

    let (terms, _) = terms(&field, &value, &of_document);

    let entries = terms.iter().map(|term| Entry::read(term, true).unwrap());
    let shown: Vec<_> = entries
        .map(|entry| (entry.context.unwrap(), entry.form, entry.text))
        .collect();
    let expected = [(0, "\0"), (0, "5"), (0, "x"), (1, "u4")];
    assert_eq!(shown, expected.map(|context| (context, "ab", "ab")));
}
