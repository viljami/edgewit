//! `concatenate_graph`, against OpenSearch 3.10.1: `concatenate.json` holds filters, a text of words between spaces, and
//! what `_analyze` answered, for 80 of 1,500 requests made at random.

use rstest::rstest;
use serde_json::{Value, json};

use super::{define, several::answered};
use crate::{
    analysis::{
        filter::Filter,
        refusal::Refusal,
        token::{Token, Tokens},
    },
    error::{ErrorKind, IndexError},
};

#[test]
fn ways_are_as_in_opensearch() {
    let cases: Vec<(Value, Value, String)> =
        serde_json::from_str(include_str!("concatenate.json")).unwrap();
    for (filters, text, expected) in cases {
        assert_eq!(answered(&filters, &text), expected, "{filters} of {text}");
    }
}

fn concatenate(settings: &Value) -> Value {
    let mut filter = settings.clone();
    filter["type"] = json!("concatenate_graph");
    filter
}

/// By hand, each with OpenSearch's answer too.
#[rstest]
#[case::by_default(json!({}), json!("a b  c "), "a b c 0-7 @0")]
#[case::several_texts(json!({}), json!(["a b ", "c", "", "d e"]), "a b 0-4 @0 | c 5-6 @101 | d e 8-11 @302")]
#[case::no_text(json!({}), json!(""), "")]
#[case::no_separator(json!({"token_separator": ""}), json!("a_b c\u{1f}d"), "a_bcd 0-7 @0")]
#[case::separator_in_a_word(json!({"token_separator": "_"}), json!("a_b c\u{1f}d"), "a__b_c_d 0-7 @0")]
#[case::separator_zero(json!({"token_separator": "\0"}), json!("a b"), "a\0b 0-3 @0")]
#[case::no_default(json!({"token_separator": null}), json!("a b"), "a b 0-3 @0")]
fn words_become_one(#[case] settings: Value, #[case] text: Value, #[case] expected: &str) {
    let filters = json!([concatenate(&settings)]);
    assert_eq!(answered(&filters, &text), expected);
}

const TWICE_THREE: &str =
    "a b c 0-5 @0 | a z c 0-5 @0 | x b c 0-5 @0 | x z c 0-5 @0 | y b c 0-5 @0 | y z c 0-5 @0";

/// The limit counts texts, and ten times it is what finding them may cost.
#[rstest]
#[case::none(json!(-1), TWICE_THREE)]
#[case::as_many(json!(6), TWICE_THREE)]
#[case::two(json!(2), "a b c 0-5 @0 | a z c 0-5 @0")]
#[case::one(json!(1), "a b c 0-5 @0")]
#[case::zero(json!(0), "! limit must be -1 (which means no limit), or > 0; got: 0")]
#[case::below(json!(-2), "! limit must be -1 (which means no limit), or > 0; got: -2")]
fn a_limit_of_texts(#[case] most: Value, #[case] expected: &str) {
    let synonyms = json!({"type": "synonym_graph", "synonyms": ["a, x, y", "b, z"]});
    let filters = json!([
        synonyms,
        concatenate(&json!({"max_graph_expansions": most}))
    ]);
    assert_eq!(answered(&filters, &json!("a b c")), expected);
}

/// What a missing word leaves on each way of several.
#[rstest]
#[case::kept(true, "a b c", "a  c 0-5 @0 | z c 0-5 @0")]
#[case::not_kept(false, "a b c", "a c 0-5 @0 | z 0-5 @0")]
#[case::kept_before_two(true, "a b c d", "a  c d 0-7 @0 | z c d 0-7 @0")]
#[case::not_kept_before_two(false, "a b c d", "a c d 0-7 @0 | z d 0-7 @0")]
#[case::kept_at_the_end(true, "q a b", "q a  0-5 @0 | q z  0-5 @0")]
#[case::not_kept_at_the_end(false, "q a b", "q a 0-5 @0 | q z 0-5 @0")]
fn stop_words_of_a_synonym(#[case] kept: bool, #[case] text: &str, #[case] expected: &str) {
    let filters = json!([
        {"type": "synonym_graph", "synonyms": ["a b, z"]},
        {"type": "stop", "stopwords": ["b"]},
        concatenate(&json!({"preserve_position_increments": kept})),
    ]);
    assert_eq!(answered(&filters, &json!(text)), expected);
}

/// Positions without a word have a separator of their own only when they are kept.
#[rstest]
#[case::kept(true, "s a s s b s", " a   b  0-11 @0")]
#[case::not_kept(false, "s a s s b s", "a b 0-11 @0")]
#[case::nothing_else(true, "s s", "")]
fn stop_words(#[case] kept: bool, #[case] text: &str, #[case] expected: &str) {
    let filters = json!([
        {"type": "stop", "stopwords": ["s"]},
        concatenate(&json!({"preserve_position_increments": kept})),
    ]);
    assert_eq!(answered(&filters, &json!(text)), expected);
}

/// The bytes that Lucene writes between words cut a word that has them.
#[rstest]
#[case::separator("\u{1f}", "a c d 0-5 @0")]
#[case::hole("\u{1e}", "ac d 0-5 @0")]
fn a_word_with_a_byte_of_lucene(#[case] with: &str, #[case] expected: &str) {
    let filters = json!([
        {"type": "pattern_replace", "pattern": "b", "replacement": with},
        concatenate(&json!({})),
    ]);
    assert_eq!(answered(&filters, &json!("abc d")), expected);
}

/// A text with an empty word has no way through it.
#[test]
fn an_empty_word() {
    let filters = json!([
        {"type": "pattern_replace", "pattern": "b", "replacement": ""},
        concatenate(&json!({})),
    ]);
    assert_eq!(answered(&filters, &json!("a b c")), "");
}

#[rstest]
#[case::two_characters(json!({"token_separator": "ab"}), "token_separator must be either empty or a single character")]
#[case::a_pair_of_halves(json!({"token_separator": "😀"}), "token_separator must be either empty or a single character")]
#[case::beyond_ascii(json!({"token_separator": "ä"}), "token_separator [ä] is not supported by Edgewit: use an ASCII character")]
fn separators_that_are_refused(#[case] settings: Value, #[case] reason: &str) {
    let error = define(&concatenate(&settings)).unwrap_err();
    assert_eq!(
        error,
        Refusal::Definition(IndexError::illegal_argument(reason))
    );
}

fn filter(settings: &Value) -> Filter {
    define(&concatenate(settings)).unwrap().unwrap()
}

/// The words `a` and `b`, with both ways from the first to the second position.
fn stacked() -> Tokens<'static> {
    let token = |text: &str| Token {
        text: text.to_owned(),
        end: 1,
        ..Token::default()
    };
    Tokens {
        text: "a",
        list: vec![token("ab"), token("ac")],
        end: 1,
        end_offset: 1,
        reads: crate::analysis::token::Reads::Token,
        flat: true,
        budget: crate::analysis::budget::Budget::default(),
        refused: None,
        cut: false,
    }
}

/// A text that is too complex has no tokens, and the reason why.
#[test]
fn too_complex() {
    let mut tokens = stacked();
    filter(&json!({"max_graph_expansions": -1})).apply(&mut tokens);
    let error = tokens.refused.unwrap();
    assert_eq!(error.kind, ErrorKind::TooComplexToDeterminizeException);
    assert_eq!(
        error.reason,
        "Determinizing automaton with 4 states and 4 transitions would require more than -1 effort."
    );
    assert_eq!(tokens.list, []);
}

/// The reason of a filter before it stays, and it makes nothing of the tokens before that.
#[test]
fn a_text_refused_before() {
    let why = IndexError::illegal_argument("no");
    let mut tokens = stacked();
    tokens.refused = Some(why.clone());
    filter(&json!({})).apply(&mut tokens);
    assert_eq!((tokens.refused, tokens.list), (Some(why), Vec::new()));
}

/// What is left of the budget pays for the states first and for the texts then.
#[rstest]
#[case::for_neither(100, 0)]
#[case::for_the_states(1900, 0)]
#[case::for_one_text(2033, 1)]
#[case::for_all(4000, 2)]
fn the_budget_ends(#[case] left: usize, #[case] made: usize) {
    let mut tokens = stacked();
    while tokens.budget.clone().spend(left) {
        tokens.budget.spend(0);
    }
    filter(&json!({})).apply(&mut tokens);
    assert_eq!(tokens.list.len(), made);
    assert_eq!(tokens.budget.is_spent(), made < 2);
    assert_eq!((tokens.flat, tokens.refused), (false, None));
}
