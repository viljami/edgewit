//! `delimited_payload`, `delimited_term_freq` and `type_as_payload`, with OpenSearch 3.10.1's answers.

use rstest::rstest;
use serde_json::{Value, json};

use super::define;
use crate::analysis::{
    chain::{Chain, Component},
    filter::Filter,
    token::{Token, Tokens},
    tokenizer::Tokenizer,
};

/// What `filters`, each a definition or a name, make of `text` as the tokenizer splits it.
fn run<'t>(tokenizer: Tokenizer, filters: &[Value], text: &'t str) -> Tokens<'t> {
    let filters = filters.iter().map(|filter| {
        let found = match filter.as_str() {
            Some(name) => Filter::named(name),
            None => define(filter),
        };
        Component::new("f", found.unwrap().unwrap())
    });
    let chain = Chain {
        char_filters: Vec::new(),
        tokenizer: Component::new("t", tokenizer),
        filters: filters.collect(),
    };
    chain.run(text)
}

/// Each token as `word*frequency` with its payload in hexadecimal digits.
fn shown(tokens: &[Token]) -> String {
    let shown = tokens.iter().map(|token| {
        let bytes = token.payload.iter().flatten();
        let bytes: Vec<String> = bytes.map(|byte| format!("{byte:02x}")).collect();
        let kept = token
            .payload
            .as_ref()
            .map(|_| format!("[{}]", bytes.concat()));
        format!(
            "{}*{}{}",
            token.text,
            token.frequency,
            kept.unwrap_or_default()
        )
    });
    shown.collect::<Vec<_>>().join(" ")
}

fn payload(settings: &Value) -> Value {
    let mut filter = settings.clone();
    filter["type"] = json!("delimited_payload");
    filter
}

#[rstest]
#[case::float(json!({}), "a|1.5 b c|-Infinity d|1e3f", "a*1[3fc00000] b*1 c*1[ff800000] d*1[447a0000]")]
#[case::int(json!({"encoding": "int"}), "a|7 b|-3", "a*1[00000007] b*1[fffffffd]")]
#[case::text(json!({"encoding": "identity"}), "|x a| || c|é|d", "*1[78] a*1[] *1[7c] c*1[c3a97c64]")]
#[case::another_delimiter(json!({"encoding": "identity", "delimiter": "/x"}), "a/xy b|c", "a*1[7879] b|c*1")]
#[case::a_number_as_the_delimiter(json!({"delimiter": 7, "encoding": "INT"}), "a75", "a*1[40a00000]")]
fn payloads(#[case] settings: Value, #[case] text: &str, #[case] expected: &str) {
    let tokens = run(Tokenizer::Whitespace(255), &[payload(&settings)], text);
    assert_eq!(shown(&tokens.list), expected);
    assert_eq!(tokens.refused, None);
}

#[rstest]
#[case::default(json!({}), "a|3 b c|2147483647", "a*3 b*1 c*2147483647")]
#[case::another_delimiter(json!({"delimiter": "/"}), "a/3 b|3", "a*3 b|3*1")]
#[case::none(json!({"delimiter": null}), "a|3", "a*3")]
fn frequencies(#[case] mut settings: Value, #[case] text: &str, #[case] expected: &str) {
    settings["type"] = json!("delimited_term_freq");
    let tokens = run(Tokenizer::Whitespace(255), &[settings], text);
    assert_eq!(shown(&tokens.list), expected);
}

const NO_NUMBER: &str = "Unable to parse";

/// The words before the text that a filter cannot read are there still.
#[rstest]
#[case::no_float("delimited_payload", "a|1 b|x", "For input string: \"x\"")]
#[case::no_text("delimited_payload", "a|1 b|", "empty String")]
#[case::two_points("delimited_payload", "a|1 b|1.2.3", "multiple points")]
#[case::no_int("int", "a|1 b|x", NO_NUMBER)]
#[case::no_int_at_all("int", "a|1 b|", "chars length is 0")]
#[case::a_sign_alone("int", "a|1 b|-", "can't convert to an int")]
#[case::a_plus("int", "a|1 b|+3", NO_NUMBER)]
#[case::too_large("int", "a|1 b|2147483648", NO_NUMBER)]
#[case::other_digits("delimited_term_freq", "a|1 b|٣", NO_NUMBER)]
#[case::two_numbers("delimited_term_freq", "a|1 b|3|4", NO_NUMBER)]
#[case::none(
    "delimited_term_freq",
    "a|1 b|0",
    "Term frequency must be 1 or greater; got 0"
)]
#[case::less(
    "delimited_term_freq",
    "a|1 b|-1",
    "Term frequency must be 1 or greater; got -1"
)]
fn unreadable(#[case] kind: &str, #[case] text: &str, #[case] expected: &str) {
    let filter = match kind {
        "int" => payload(&json!({"encoding": "int"})),
        kind => json!({"type": kind}),
    };
    let tokens = run(Tokenizer::Whitespace(255), &[filter], text);
    assert_eq!(tokens.refused.unwrap().reason, expected);
    assert_eq!(tokens.list.len(), 1);
}

/// A filter that stops reading before the text never sees it.
#[rstest]
#[case::stops(1, false, true)]
#[case::reads_all(1, true, false)]
#[case::reads_it(2, false, false)]
fn after_a_limit(#[case] most: usize, #[case] all: bool, #[case] is_read: bool) {
    let limit = json!({"type": "limit", "max_token_count": most, "consume_all_tokens": all});
    let filters = [json!("delimited_payload"), limit];
    let tokens = run(Tokenizer::Whitespace(255), &filters, "a|1 b|x");
    assert_eq!(tokens.refused.is_none(), is_read);
}

#[rstest]
#[case::type_name(&[json!("type_as_payload")], "x", "x*1[776f7264]")]
#[case::both(&[json!("delimited_term_freq"), json!("delimited_payload")], "a|3 b", "a*3 b*1")]
#[case::parts(&[payload(&json!({"encoding": "identity"})), json!({"type": "word_delimiter"})], "a-b|y z|q", "a*1 b*1 z*1[71]")]
#[case::copies(&[json!("delimited_term_freq"), json!({"type": "edge_ngram", "max_gram": 2})], "ab|3", "a*3 ab*3")]
#[case::shingles(&[json!("delimited_term_freq"), json!("shingle")], "a|3 b|2", "a*3 a b*3 b*2")]
#[case::grams(
    &[json!("delimited_term_freq"), json!({"type": "common_grams", "common_words": ["a"]})],
    "a|3 b|2", "a*3 a_b*1 b*2"
)]
#[case::one(&[json!("delimited_term_freq"), json!("fingerprint")], "a|3 b|2", "a b*1")]
fn with_other_filters(#[case] filters: &[Value], #[case] text: &str, #[case] expected: &str) {
    let tokens = run(Tokenizer::Whitespace(255), filters, text);
    assert_eq!(shown(&tokens.list), expected);
}

const NOT_ONE: &str = "Setting [delimiter] must be a single, non-null character. [";

/// OpenSearch fails with a 500 for the first, and halves the second.
#[rstest]
#[case::no_delimiter("delimited_payload", "")]
#[case::two_units("delimited_payload", "😀")]
#[case::none("delimited_term_freq", "")]
#[case::two("delimited_term_freq", "ab")]
#[case::long("delimited_term_freq", "😀")]
fn delimiters(#[case] kind: &str, #[case] delimiter: &str) {
    let refused = define(&json!({"type": kind, "delimiter": delimiter})).unwrap_err();
    let expected = format!("{NOT_ONE}{delimiter}] was provided.");
    assert_eq!(refused.into_error().reason, expected);
}

/// `multiplexer` stops where one of its chains does, and shows what they set.
#[test]
fn in_a_multiplexer() {
    let of = |name| vec![Filter::named(name).unwrap().unwrap()];
    let several = Filter::Several(vec![of("delimited_term_freq"), of("lowercase")]);
    assert_eq!(
        [
            several.has_frequencies(),
            several.has_payloads(),
            several.refuses()
        ],
        [true, false, true]
    );
    let chain = Chain {
        char_filters: Vec::new(),
        tokenizer: Component::new("t", Tokenizer::Whitespace(255)),
        filters: vec![Component::new("m", several)],
    };
    let tokens = chain.run("A|2 B|x");
    assert_eq!(shown(&tokens.list), "A*2 a|2*1");
    assert_eq!(tokens.refused.unwrap().reason, NO_NUMBER);
}
