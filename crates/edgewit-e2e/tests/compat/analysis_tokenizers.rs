//! The tokenizers and their settings in `_analyze`, as OpenSearch 3.10.1 answers them.
//! <https://docs.opensearch.org/3.10/analyzers/tokenizers/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::analyzed::places_and_types;

#[rstest]
#[case::standard(json!({"type": "standard"}), "The 2 QUICK Brown-Foxes jumped, don't 1.5", &["The 0-3 @0 <ALPHANUM>", "2 4-5 @1 <NUM>", "QUICK 6-11 @2 <ALPHANUM>", "Brown 12-17 @3 <ALPHANUM>", "Foxes 18-23 @4 <ALPHANUM>", "jumped 24-30 @5 <ALPHANUM>", "don't 32-37 @6 <ALPHANUM>", "1.5 38-41 @7 <NUM>"])]
#[case::standard_max_token_length(json!({"type": "standard", "max_token_length": 5}), "jumped 1234567 a", &["jumpe 0-5 @0 <ALPHANUM>", "d 5-6 @1 <ALPHANUM>", "12345 7-12 @2 <NUM>", "67 12-14 @3 <NUM>", "a 15-16 @4 <ALPHANUM>"])]
#[case::standard_armenian(json!({"type": "standard"}), "հայ\u{58A}եր դ\u{55A}ա բ\u{55F}գ այ\u{55E}ո \u{55B} 1\u{55C}2", &["հայ 0-3 @0 <ALPHANUM>", "եր 4-6 @1 <ALPHANUM>", "դ 7-8 @2 <ALPHANUM>", "ա 9-10 @3 <ALPHANUM>", "բ 11-12 @4 <ALPHANUM>", "գ 13-14 @5 <ALPHANUM>", "այ\u{55E}ո 15-19 @6 <ALPHANUM>", "\u{55B} 20-21 @7 <ALPHANUM>", "1\u{55C}2 22-25 @8 <ALPHANUM>"])]
#[case::letter(json!({"type": "letter"}), "You're the 1st! ৰাজা", &["You 0-3 @0 word", "re 4-6 @1 word", "the 7-10 @2 word", "st 12-14 @3 word", "ৰ 16-17 @4 word", "জ 18-19 @5 word"])]
#[case::lowercase(json!({"type": "lowercase"}), "THE 2 Brown-Foxes ÄÖ", &["the 0-3 @0 word", "brown 6-11 @1 word", "foxes 12-17 @2 word", "äö 18-20 @3 word"])]
#[case::whitespace(json!({"type": "whitespace"}), "The 2 QUICK\tBrown-Foxes.\u{a0}x", &["The 0-3 @0 word", "2 4-5 @1 word", "QUICK 6-11 @2 word", "Brown-Foxes.\u{a0}x 12-26 @3 word"])]
#[case::whitespace_max_token_length(json!({"type": "whitespace", "max_token_length": 3}), "jumped a1b2c3d", &["jum 0-3 @0 word", "ped 3-6 @1 word", "a1b 7-10 @2 word", "2c3 10-13 @3 word", "d 13-14 @4 word"])]
#[case::keyword(json!({"type": "keyword"}), "New York  City ", &["New York  City  0-15 @0 word"])]
#[case::pattern_default(json!({"type": "pattern"}), "The foo_bar_size's default is 5.", &["The 0-3 @0 word", "foo_bar_size 4-16 @1 word", "s 17-18 @2 word", "default 19-26 @3 word", "is 27-29 @4 word", "5 30-31 @5 word"])]
#[case::pattern_split(json!({"type": "pattern", "pattern": ","}), "comma,separated,,values,", &["comma 0-5 @0 word", "separated 6-15 @1 word", "values 17-23 @2 word"])]
#[case::pattern_group(json!({"type": "pattern", "pattern": "\"((?:\\\\\"|[^\"]|\\\\\")*)\"", "group": 1}), "\"value\", \"value with embedded\"", &["value 1-6 @0 word", "value with embedded 10-29 @1 word"])]
#[case::pattern_whole_match(json!({"type": "pattern", "pattern": "[a-z]+", "group": 0, "flags": "CASE_INSENSITIVE"}), "ab1CD-e", &["ab 0-2 @0 word", "CD 3-5 @1 word", "e 6-7 @2 word"])]
#[case::simple_pattern(json!({"type": "simple_pattern", "pattern": "[0123456789]{3}"}), "fd-786-335-514-x", &["786 3-6 @0 word", "335 7-10 @1 word", "514 11-14 @2 word"])]
#[case::simple_pattern_any(json!({"type": "simple_pattern", "pattern": "[a-c]+~|x."}), "abc xy abz", &["xy 4-6 @0 word"])]
#[case::simple_pattern_split(json!({"type": "simple_pattern_split", "pattern": "_"}), "an_underscored_phrase__x", &["an 0-2 @0 word", "underscored 3-14 @1 word", "phrase 15-21 @2 word", "x 23-24 @3 word"])]
#[case::char_group(json!({"type": "char_group", "tokenize_on_chars": ["whitespace", "-", "\\n"]}), "The QUICK brown-fox\nx", &["The 0-3 @0 word", "QUICK 4-9 @1 word", "brown 10-15 @2 word", "fox 16-19 @3 word", "x 20-21 @4 word"])]
#[case::char_group_classes(json!({"type": "char_group", "tokenize_on_chars": ["digit", "punctuation", "symbol"]}), "a1b,c+d e", &["a 0-1 @0 word", "b 2-3 @1 word", "c 4-5 @2 word", "d e 6-9 @3 word"])]
#[case::ngram_default(json!({"type": "ngram"}), "Quick", &["Q 0-1 @0 word", "Qu 0-2 @1 word", "u 1-2 @2 word", "ui 1-3 @3 word", "i 2-3 @4 word", "ic 2-4 @5 word", "c 3-4 @6 word", "ck 3-5 @7 word", "k 4-5 @8 word"])]
#[case::ngram_token_chars(json!({"type": "ngram", "min_gram": 2, "max_gram": 3, "token_chars": ["letter", "digit"]}), "2 Quick Fox.", &["Qu 2-4 @0 word", "Qui 2-5 @1 word", "ui 3-5 @2 word", "uic 3-6 @3 word", "ic 4-6 @4 word", "ick 4-7 @5 word", "ck 5-7 @6 word", "Fo 8-10 @7 word", "Fox 8-11 @8 word", "ox 9-11 @9 word"])]
#[case::ngram_custom_token_chars(json!({"type": "ngram", "min_gram": 2, "max_gram": 2, "token_chars": ["letter", "custom"], "custom_token_chars": "+-_"}), "a+b c_d.e", &["a+ 0-2 @0 word", "+b 1-3 @1 word", "c_ 4-6 @2 word", "_d 5-7 @3 word"])]
#[case::edge_ngram_default(json!({"type": "edge_ngram"}), "Quick Fox", &["Q 0-1 @0 word", "Qu 0-2 @1 word"])]
#[case::edge_ngram_token_chars(json!({"type": "edge_ngram", "min_gram": 2, "max_gram": 10, "token_chars": ["letter"]}), "2 Quick Fox", &["Qu 2-4 @0 word", "Qui 2-5 @1 word", "Quic 2-6 @2 word", "Quick 2-7 @3 word", "Fo 8-10 @4 word", "Fox 8-11 @5 word"])]
#[case::path_hierarchy(json!({"type": "path_hierarchy"}), "/one/two/three", &["/one 0-4 @0 word", "/one/two 0-8 @1 word", "/one/two/three 0-14 @2 word"])]
#[case::path_hierarchy_settings(json!({"type": "path_hierarchy", "delimiter": "-", "replacement": "/", "skip": 2}), "one-two-three-four-five", &["/three 7-13 @0 word", "/three/four 7-18 @1 word", "/three/four/five 7-23 @2 word"])]
#[case::path_hierarchy_reverse(json!({"type": "path_hierarchy", "delimiter": "-", "replacement": "/", "skip": 1, "reverse": true}), "one-two-three-four", &["one/two/three/ 0-14 @0 word", "two/three/ 4-14 @1 word", "three/ 8-14 @2 word"])]
#[case::path_hierarchy_old_name(json!({"type": "PathHierarchy"}), "a/b", &["a 0-1 @0 word", "a/b 0-3 @1 word"])]
#[tokio::test]
async fn tokenizers(#[case] tokenizer: Value, #[case] text: &str, #[case] expected: &[&str]) {
    let body = json!({"tokenizer": tokenizer, "text": text});

    assert_eq!(places_and_types("/_analyze", &body).await, expected);
}
