//! What a filter makes of a text is never more than it says, for texts that it makes the most of.

use rstest::rstest;
use serde_json::{Value, json};

use super::Size;
use crate::analysis::{
    chain::Chain, definitions::Definitions, dictionaries::tests::folder, differences::Differences,
    filter::Filter, registry::Analyzers, token::Token,
};

/// The filter of `settings`, in a chain after a tokenizer of words between spaces, or for `cjk_bigram` the usual one.
fn chain(settings: &Value) -> Chain {
    let patterns = "<h><classes>日</classes><patterns>1日</patterns></h>";
    std::fs::write(folder().path().join("growth.xml"), patterns).unwrap();
    let mut definitions = Definitions::default();
    let is_cjk = settings["type"] == "cjk_bigram";
    let tokenizer = if is_cjk { "standard" } else { "whitespace" };
    definitions.set("analyzer.a.tokenizer", &json!(tokenizer));
    definitions.set("analyzer.a.filter", &json!(["it"]));
    for (key, value) in settings.as_object().unwrap() {
        definitions.set(&format!("filter.it.{key}"), value);
    }
    let analyzers = Analyzers::build(&definitions, Differences::ANY).unwrap();
    analyzers.analyzer("a").unwrap().chain().clone()
}

fn size(tokens: &[Token]) -> Size {
    let lengths = tokens.iter().map(|token| token.text.len());
    Size {
        count: tokens.len(),
        bytes: lengths.clone().sum(),
        longest: lengths.max().unwrap_or(0),
    }
}

#[rstest]
#[case::ngram(json!({"type": "ngram", "min_gram": 1, "max_gram": 4}), "abcdefgh")]
#[case::ngram_of_long_letters(json!({"type": "ngram", "min_gram": 1, "max_gram": 2}), "😀😀😀")]
#[case::ngram_and_the_word(json!({"type": "ngram", "min_gram": 9, "max_gram": 9, "preserve_original": true}), "abc de")]
#[case::edge_ngram(json!({"type": "edge_ngram", "min_gram": 1, "max_gram": 9}), "abcdefgh ab")]
#[case::shingles(json!({"type": "shingle", "min_shingle_size": 2, "max_shingle_size": 4}), "a b c d e f g h")]
#[case::shingles_far_apart(json!({"type": "shingle", "token_separator": "<------>"}), "a b c d e f g h")]
#[case::shingles_of_one_size(
    json!({"type": "shingle", "min_shingle_size": 6, "max_shingle_size": 6, "output_unigrams": false}),
    "abcdef abcdef abcdef abcdef abcdef abcdef abcdef abcdef abcdef"
)]
#[case::captures(json!({"type": "pattern_capture", "patterns": ["(.)", "(..)"]}), "abcdefgh")]
#[case::captures_of_the_rest(json!({"type": "pattern_capture", "patterns": ["(?=(.*))."]}), "abcdefgh")]
#[case::common_grams(json!({"type": "common_grams", "common_words": ["a"]}), "a a a a a a")]
#[case::parts(
    json!({"type": "word_delimiter", "catenate_all": true, "catenate_words": true, "preserve_original": true}),
    "a-b-c-1-2-d"
)]
#[case::parts_as_a_graph(
    json!({"type": "word_delimiter_graph", "catenate_all": true, "catenate_words": true, "preserve_original": true}),
    "a-b-c-1-2-d"
)]
#[case::min_hash(json!({"type": "min_hash", "hash_count": 3, "bucket_count": 2, "hash_set_size": 2}), "a b c d e f g h i j k l m n o p")]
#[case::hunspell(json!({"type": "hunspell", "locale": "large"}), "a b a")]
#[case::hunspell_of_a_long_stem(json!({"type": "hunspell", "locale": "long"}), "a a a")]
#[case::synonyms(json!({"type": "synonym", "synonyms": ["a => bcdef ghi, xyzxyzxyzxyz"]}), "a a a")]
#[case::synonyms_as_a_graph(json!({"type": "synonym_graph", "synonyms": ["a => bcdef ghi, xyzxyzxyzxyz"]}), "a a a")]
#[case::stems(json!({"type": "stemmer_override", "rules": ["a => abcdefgh"]}), "a a a")]
#[case::replacement(json!({"type": "pattern_replace", "pattern": "a", "replacement": "xyzxyz"}), "aaa a")]
#[case::fingerprint(json!({"type": "fingerprint", "separator": "+"}), "a b c d e f")]
#[case::characters_and_pairs(json!({"type": "cjk_bigram", "output_unigrams": true}), "日本語カタカナ a")]
#[case::concatenated(json!({"type": "concatenate_graph"}), "a b c d e f g h")]
#[case::concatenated_with_separators_inside(json!({"type": "concatenate_graph", "token_separator": "a"}), "aaaaaa aaaaaa")]
#[case::compound(json!({"type": "dictionary_decompounder", "word_list": ["日", "日日", "日日日"], "min_subword_size": 1}), "日日日日日日日日日日")]
#[case::hyphenated(json!({"type": "hyphenation_decompounder", "word_list": ["日", "日日", "日日日"], "min_subword_size": 1, "hyphenation_patterns_path": "growth.xml"}), "日日日日日日日日日日")]
#[case::folded(json!({"type": "asciifolding", "preserve_original": true}), "ﬃ Æ é")]
fn a_filter_makes_no_more_than_it_says(#[case] settings: Value, #[case] text: &str) {
    let chain = chain(&settings);
    let words = chain.tokenize(text, |_| {}).list;
    let (most, _) = chain.filters[0].part.grows(size(&words));

    let made = size(&chain.run(text).list);

    let holds =
        made.count <= most.count && made.bytes <= most.bytes && made.longest <= most.longest;
    assert!(holds, "{made:?}, said {most:?}");
}

/// Each chain of a `multiplexer` counts, and each filter of a chain what the one before made.
#[test]
fn chains_apart_add_up() {
    let before = Size {
        count: 2,
        bytes: 10,
        longest: 6,
    };
    let twice = || vec![Filter::Repeat, Filter::Repeat];

    let (most, spends) = Filter::Several(vec![twice(), vec![]]).grows(before);

    let expected = Size {
        count: 10,
        bytes: 50,
        longest: 6,
    };
    assert_eq!((most, spends), (expected, true));
}
