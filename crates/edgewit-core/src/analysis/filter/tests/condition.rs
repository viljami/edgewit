//! Filters that a script decides on (ADR 0494), where Lucene's `ConditionalTokenFilter` hands rows of words to others.
//! What scripts read of a word is in the compat tests (`definition_scripts.rs`).

use rstest::rstest;
use serde_json::{Value, json};

use super::several::answered;

fn condition(script: &str, filters: &Value) -> Value {
    json!({"type": "condition", "filter": filters, "script": {"source": script}})
}

#[rstest]
#[case::rows_are_texts("token.position != 2", json!(["shingle"]), "a b c d e",
    "a 0-1 @0 | a b 0-3 @0 x2 | b 2-3 @1 | c 4-5 @2 | d 6-7 @3 | d e 6-9 @3 x2 | e 8-9 @4")]
#[case::words_that_go("token.position > 0", json!(["stop"]), "x the a y the", "x 0-1 @0 | y 8-9 @3")]
#[case::before_another("token.term.length() == 3", json!(["stop"]), "the b", "b 4-5 @1")]
#[case::a_cut_ends_the_text("token.position != 1", json!(["limit"]), "a b c d", "a 0-1 @0")]
#[case::the_end_of_a_row("token.position < 2", json!(["fingerprint"]), "b a c", "a b 0-5 @0 | c 4-5 @2")]
fn a_row_of_words(
    #[case] script: &str,
    #[case] filters: Value,
    #[case] text: &str,
    #[case] expected: &str,
) {
    assert_eq!(
        answered(&json!([condition(script, &filters)]), &json!(text)),
        expected
    );
}

/// Words at the position of the one before, of which the script takes the second.
#[test]
fn a_row_that_starts_beside_another_word() {
    let filters = json!([
        "keyword_repeat",
        condition("token.keyword == false", &json!(["uppercase"])),
    ]);
    assert_eq!(
        answered(&filters, &json!("ab cd")),
        "ab 0-2 @0 | AB 0-2 @0 | cd 3-5 @1 | CD 3-5 @1"
    );
    let filters = json!([
        "keyword_repeat",
        condition("token.keyword == false", &json!(["stop"])),
    ]);
    assert_eq!(
        answered(&filters, &json!("the ab")),
        "the 0-3 @0 | ab 4-6 @1 | ab 4-6 @1"
    );
}

/// The script and the filters fail in the order of the words.
#[rstest]
#[case::script_after("a|1 b", "! runtime error")]
#[case::filter_before("a|x b", "! Unable to parse")]
fn the_first_failure(#[case] text: &str, #[case] expected: &str) {
    let script = "if (token.position == 1) { throw new IllegalArgumentException('no') } true";
    let filters = json!([condition(script, &json!(["delimited_term_freq"]))]);
    assert_eq!(answered(&filters, &json!(text)), expected);
}

/// Offsets are those of Java's `char`s, also for a word that starts before the last one ended.
#[test]
fn offsets_count_as_java() {
    let script =
        |source: &str| json!({"type": "predicate_token_filter", "script": {"source": source}});
    let filters = json!([script("token.startOffset == 3 && token.endOffset == 5")]);
    assert_eq!(answered(&filters, &json!("𝄞 äb 𝄞")), "äb 3-5 @1");
    let filters = json!([
        {"type": "shingle"},
        script("token.startOffset == 3 || token.positionLength == 2 && token.endOffset == 5"),
    ]);
    assert_eq!(
        answered(&filters, &json!("𝄞 äb c")),
        "𝄞 äb 0-5 @0 x2 | äb 3-5 @1 | äb c 3-7 @1 x2"
    );
}

#[test]
fn a_filter_that_needs_the_whole_text() {
    let filters = json!([condition("true", &json!(["concatenate_graph"]))]);
    assert_eq!(
        answered(&filters, &json!("a b")),
        "! ScriptedConditionTokenFilter [__anonymous__condition] cannot have a [concatenate_graph] filter"
    );
}
