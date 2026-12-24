use serde_json::{Value, json};

use super::*;

/// The paths, words and whether each is kept once, of a document that has `text` in the field `f`.
fn kept(field: &Value, text: &str) -> Vec<(String, Vec<String>, bool)> {
    let mappings = Mappings::parse(&json!({"properties": {"f": field}})).unwrap();
    let source = json!({ "f": text }).to_string();
    let values = crate::fields::indexed(&mappings, "1", &source).into_iter();
    values
        .filter_map(|(path, value)| match value {
            Indexed::Text(text, analyzer) => {
                let tokens = analyzer.analyze_values(&[text]).concat();
                let words = tokens.into_iter().map(|token| token.text).collect();
                Some((path, words, analyzer.keeps_once()))
            }
            _ => None,
        })
        .collect()
}

fn row(path: &str, words: &[&str], once: bool) -> (String, Vec<String>, bool) {
    let words = words.iter().map(|&word| word.to_owned()).collect();
    (path.to_owned(), words, once)
}

#[test]
fn a_plain_field_keeps_every_word() {
    let kept = kept(&json!({"type": "text"}), "a b a");
    assert_eq!(kept, [row("f", &["a", "b", "a"], false)]);
}

#[test]
fn docs_keeps_each_word_once() {
    let kept = kept(&json!({"type": "text", "index_options": "docs"}), "a b");
    assert_eq!(kept, [row("f", &["a", "b"], true)]);
}

#[test]
fn pairs_and_starts_have_paths_of_their_own() {
    let field = json!({"type": "text", "index_phrases": true, "index_prefixes": {"min_chars": 1, "max_chars": 2}});
    assert_eq!(
        kept(&field, "one two"),
        [
            row("f", &["one", "two"], false),
            row("f._index_phrase", &["one two"], false),
            row("f._index_prefix", &["o", "on", "t", "tw"], false),
        ]
    );
}

/// Without places of words nothing reads how often a start occurs either, with `freqs` too.
#[test]
fn starts_without_places_are_kept_once() {
    for (options, once) in [("docs", true), ("freqs", false)] {
        let field = json!({"type": "text", "index_prefixes": {}, "index_options": options});
        let kept = kept(&field, "one");
        assert_eq!(
            kept,
            [
                row("f", &["one"], once),
                row("f._index_prefix", &["on", "one"], true)
            ]
        );
    }
}
