//! Cutting a text into words.

use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn cut(json: Value, text: &str, is_first: bool) -> Vec<String> {
    let words: Words = serde_json::from_value(json).unwrap();
    let part = Part {
        text: text.to_owned(),
        is_first,
    };
    words
        .cut(vec![part])
        .into_iter()
        .map(|part| part.text)
        .collect()
}

#[rstest]
#[case::bert(json!({"type": "BertPreTokenizer"}), " it's hot. ", &["it", "'", "s", "hot", "."])]
#[case::spaces(json!({"type": "WhitespaceSplit"}), " it's\t hot. ", &["it's", "hot."])]
#[case::marks(json!({"type": "Metaspace", "replacement": "_"}), "it is", &["_it", "_is"])]
#[case::space_before(json!({"type": "Metaspace", "replacement": "_"}), " it  is", &["_it", "_", "_is"])]
#[case::never(json!({"type": "Metaspace", "replacement": "_", "prepend_scheme": "never"}), "it is", &["it", "_is"])]
#[case::in_older_files(json!({"type": "Metaspace", "replacement": "_", "add_prefix_space": false}), "it is", &["it", "_is"])]
#[case::one_piece(json!({"type": "Metaspace", "replacement": "_", "split": false}), "it is", &["_it_is"])]
fn a_text_is_cut(#[case] json: Value, #[case] text: &str, #[case] words: &[&str]) {
    assert_eq!(cut(json, text, true), words);
}

#[rstest]
#[case::start("it is", true, &["_it", "is"])]
#[case::later("it is", false, &["it", "is"])]
#[case::after_a_space(" it is", true, &["it", "is"])]
fn only_the_first_word_gets_a_mark(
    #[case] text: &str,
    #[case] is_first: bool,
    #[case] words: &[&str],
) {
    let json = json!({"type": "Sequence", "pretokenizers": [
        {"type": "WhitespaceSplit"}, {"type": "Metaspace", "replacement": "_", "prepend_scheme": "first"}
    ]});
    assert_eq!(cut(json, text, is_first), words);
}
