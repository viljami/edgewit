//! The char filters and their settings in `_analyze`, as OpenSearch 3.10.1 answers them: tokens keep the offsets of the
//! text that was sent.
//! <https://docs.opensearch.org/3.10/analyzers/character-filters/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::analyzed::places;

#[rstest]
#[case::html_tags(json!({"type": "html_strip"}), "<p>I&apos;m <b>so</b> happy!</p>", &["I'm 3-11 @0", "so 15-21 @1", "happy! 22-28 @2"])]
#[case::html_references(json!({"type": "html_strip"}), "&lt;a&gt; caf&eacute; &#65;&#x42; &unknown; AT&amp;T", &["<a> 0-9 @0", "café 10-21 @1", "AB 22-33 @2", "&unknown; 34-43 @3", "AT&T 44-52 @4"])]
#[case::html_break_is_a_line(json!({"type": "html_strip"}), "one<br/>two<li>three", &["one 0-3 @0", "two 8-11 @1", "three 15-20 @2"])]
#[case::html_inline_tags_join(json!({"type": "html_strip"}), "so<b>me</b><span>one</span>", &["someone 0-27 @0"])]
#[case::html_scripts_and_styles(json!({"type": "html_strip"}), "a<script>if (x < 1) y()</script>b <style>p {}</style>c", &["a 0-1 @0", "b 32-33 @1", "c 53-54 @2"])]
#[case::html_comments(json!({"type": "html_strip"}), "a<!-- no <b> -->b <![CDATA[c < d]]> e", &["ab 0-17 @0", "c 27-28 @1", "< 29-30 @2", "d 31-35 @3", "e 36-37 @4"])]
#[case::html_quoted_attribute(json!({"type": "html_strip"}), "a <img alt=\"x > y\"> b", &["a 0-1 @0", "b 20-21 @1"])]
#[case::html_open_bracket_alone(json!({"type": "html_strip"}), "1 < 2 and <3", &["1 0-1 @0", "< 2-3 @1", "2 4-5 @2", "and 6-9 @3", "<3 10-12 @4"])]
#[case::html_escaped_tags(json!({"type": "html_strip", "escaped_tags": ["b"]}), "<p>a <b>bold</b> <i>word</i></p>", &["a 3-4 @0", "<b>bold</b> 5-16 @1", "word 20-28 @2"])]
#[case::mapping_longest_wins(json!({"type": "mapping", "mappings": ["a=>1", "ab=>2", "abc => 3"]}), "abcabaa x", &["3211 0-7 @0", "x 8-9 @1"])]
#[case::mapping_to_longer(json!({"type": "mapping", "mappings": [":)=>happy", ":(=>sad"]}), "I am :) or :( now", &["I 0-1 @0", "am 2-4 @1", "happy 5-7 @2", "or 8-10 @3", "sad 11-13 @4", "now 14-17 @5"])]
#[case::mapping_to_nothing(json!({"type": "mapping", "mappings": ["-=>"]}), "e-mail foo-bar baz", &["email 0-6 @0", "foobar 7-14 @1", "baz 15-18 @2"])]
#[case::mapping_escapes(json!({"type": "mapping", "mappings": ["\\u0061 => \\u0062", "\\n=>_"]}), "a\na x", &["b_b 0-3 @0", "x 4-5 @1"])]
#[case::mapping_digits(json!({"type": "mapping", "mappings": ["٠=>0", "١=>1", "٢=>2"]}), "٢٠١ x", &["201 0-3 @0", "x 4-5 @1"])]
#[case::pattern_removes(json!({"type": "pattern_replace", "pattern": "-", "replacement": ""}), "123-456 a-b", &["123456 0-7 @0", "ab 8-11 @1"])]
#[case::pattern_with_groups(json!({"type": "pattern_replace", "pattern": "(\\d+)-(?=\\d)", "replacement": "$1_"}), "123-456-789 x", &["123_456_789 0-11 @0", "x 12-13 @1"])]
#[case::pattern_named_group(json!({"type": "pattern_replace", "pattern": "(?<first>\\w)(\\w*)", "replacement": "${first}."}), "alpha beta", &["a. 0-5 @0", "b. 6-10 @1"])]
#[case::pattern_flags(json!({"type": "pattern_replace", "pattern": "B", "replacement": "-", "flags": "CASE_INSENSITIVE"}), "abc ABC", &["a-c 0-3 @0", "A-C 4-7 @1"])]
#[case::pattern_escaped_dollar(json!({"type": "pattern_replace", "pattern": "USD", "replacement": "\\$"}), "USD5 x", &["$5 0-4 @0", "x 5-6 @1"])]
#[case::pattern_grows(json!({"type": "pattern_replace", "pattern": "(?<=[a-z])(?=[A-Z])", "replacement": " "}), "fooBarBaz x", &["foo 0-2 @0", "Bar 3-5 @1", "Baz 6-9 @2", "x 10-11 @3"])]
#[tokio::test]
async fn char_filters(#[case] filter: Value, #[case] text: &str, #[case] expected: &[&str]) {
    let body = json!({"tokenizer": "whitespace", "char_filter": [filter], "text": text});

    assert_eq!(places("/_analyze", &body).await, expected);
}
