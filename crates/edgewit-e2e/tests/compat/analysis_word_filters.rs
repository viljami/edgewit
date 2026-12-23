//! The token filters that can give several tokens for one, or leave one that spans several positions, in `_analyze`, as
//! OpenSearch 3.10.1 answers them.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::analyzed::places;

async fn filtered(filter: &Value, text: &str) -> Vec<String> {
    let filter = if filter.is_array() {
        filter.clone()
    } else {
        json!([filter])
    };
    let body = json!({"tokenizer": "whitespace", "filter": filter, "text": text});
    places("/_analyze", &body).await
}

/// The filter of the type `kind` with `settings`.
fn of_type(kind: &str, settings: &Value) -> Value {
    let mut filter = settings.clone();
    filter["type"] = json!(kind);
    filter
}

#[rstest]
#[case::ngram(json!("ngram"), "fox", &["f 0-3 @0", "fo 0-3 @0", "o 0-3 @0", "ox 0-3 @0", "x 0-3 @0"])]
#[case::ngram_sizes(json!({"type": "ngram", "min_gram": 2, "max_gram": 3}), "quick ox a", &["qu 0-5 @0", "qui 0-5 @0", "ui 0-5 @0", "uic 0-5 @0", "ic 0-5 @0", "ick 0-5 @0", "ck 0-5 @0", "ox 6-8 @1"])]
#[case::ngram_original(json!({"type": "ngram", "min_gram": 2, "max_gram": 3, "preserve_original": true}), "quick a", &["qu 0-5 @0", "qui 0-5 @0", "ui 0-5 @0", "uic 0-5 @0", "ic 0-5 @0", "ick 0-5 @0", "ck 0-5 @0", "quick 0-5 @0", "a 6-7 @1"])]
#[case::ngram_surrogates(json!({"type": "ngram", "min_gram": 1, "max_gram": 2}), "a😀b", &["a 0-4 @0", "a😀 0-4 @0", "😀 0-4 @0", "😀b 0-4 @0", "b 0-4 @0"])]
#[case::edge_ngram(json!("edge_ngram"), "fox dog", &["f 0-3 @0", "d 4-7 @1"])]
#[case::edge_ngram_sizes(json!({"type": "edge_ngram", "min_gram": 2, "max_gram": 4}), "quick a ox", &["qu 0-5 @0", "qui 0-5 @0", "quic 0-5 @0", "ox 8-10 @2"])]
#[case::edge_ngram_original(json!({"type": "edge_ngram", "min_gram": 2, "max_gram": 3, "preserve_original": true}), "quick a ox", &["qu 0-5 @0", "qui 0-5 @0", "quick 0-5 @0", "a 6-7 @1", "ox 8-10 @2"])]
#[case::edge_ngram_back(json!({"type": "edge_ngram", "min_gram": 1, "max_gram": 2, "side": "back"}), "fox", &["x 0-3 @0", "ox 0-3 @0"])]
#[case::shingle(json!("shingle"), "one two three", &["one 0-3 @0", "one two 0-7 @0 x2", "two 4-7 @1", "two three 4-13 @1 x2", "three 8-13 @2"])]
#[case::shingle_sizes(json!({"type": "shingle", "min_shingle_size": 3, "max_shingle_size": 4}), "a b c d e", &["a 0-1 @0", "a b c 0-5 @0 x3", "a b c d 0-7 @0 x4", "b 2-3 @1", "b c d 2-7 @1 x3", "b c d e 2-9 @1 x4", "c 4-5 @2", "c d e 4-9 @2 x3", "d 6-7 @3", "e 8-9 @4"])]
#[case::shingle_only(json!({"type": "shingle", "output_unigrams": false}), "one two three", &["one two 0-7 @0", "two three 4-13 @1"])]
#[case::shingle_only_of_one(json!({"type": "shingle", "output_unigrams": false}), "one", &[])]
#[case::shingle_one_if_none(json!({"type": "shingle", "output_unigrams": false, "output_unigrams_if_no_shingles": true}), "one", &["one 0-3 @0"])]
#[case::shingle_separator(json!({"type": "shingle", "token_separator": "+"}), "one two", &["one 0-3 @0", "one+two 0-7 @0 x2", "two 4-7 @1"])]
#[case::shingle_no_separator(json!({"type": "shingle", "token_separator": ""}), "one two", &["one 0-3 @0", "onetwo 0-7 @0 x2", "two 4-7 @1"])]
#[case::keyword_repeat(json!("keyword_repeat"), "foxes run", &["foxes 0-5 @0", "foxes 0-5 @0", "run 6-9 @1", "run 6-9 @1"])]
#[case::remove_duplicates(json!("remove_duplicates"), "the the", &["the 0-3 @0", "the 4-7 @1"])]
#[case::asciifolding_original(json!({"type": "asciifolding", "preserve_original": true}), "açaí fox", &["acai 0-4 @0", "açaí 0-4 @0", "fox 5-8 @1"])]
#[case::pattern_capture(json!({"type": "pattern_capture", "patterns": ["(\\w+)@(\\w+)", "(\\d+)"]}), "ab12@cd fox", &["ab12@cd 0-7 @0", "ab12 0-7 @0", "12 0-7 @0", "cd 0-7 @0", "fox 8-11 @1"])]
#[case::pattern_capture_only(json!({"type": "pattern_capture", "patterns": ["([a-z]+)", "(\\d+)"], "preserve_original": false}), "ab12cd 7 -", &["ab 0-6 @0", "12 0-6 @0", "cd 0-6 @0", "7 7-8 @1", "- 9-10 @2"])]
#[case::pattern_capture_flat(json!({"type": "pattern_capture", "patterns": "(((a)b)c)"}), "abcd", &["abcd 0-4 @0", "abc 0-4 @0", "ab 0-4 @0", "a 0-4 @0"])]
#[case::common_grams(json!({"type": "common_grams", "common_words": ["the", "is"]}), "the fox is a dog", &["the 0-3 @0", "the_fox 0-7 @0 x2", "fox 4-7 @1", "fox_is 4-10 @1 x2", "is 8-10 @2", "is_a 8-12 @2 x2", "a 11-12 @3", "dog 13-16 @4"])]
#[case::common_grams_query(json!({"type": "common_grams", "common_words": ["the", "is"], "query_mode": true}), "the fox is a dog", &["the_fox 0-7 @0", "fox_is 4-10 @1", "is_a 8-12 @2", "a 11-12 @3", "dog 13-16 @4"])]
#[case::common_grams_query_last(json!({"type": "common_grams", "common_words": ["the"], "query_mode": true}), "a dog in the", &["a 0-1 @0", "dog 2-5 @1", "in_the 6-12 @2"])]
#[case::common_grams_case(json!({"type": "common_grams", "common_words": ["the"], "ignore_case": true}), "The fox", &["The 0-3 @0", "The_fox 0-7 @0 x2", "fox 4-7 @1"])]
#[case::common_grams_keep_case(json!({"type": "common_grams", "common_words": ["the"]}), "The fox", &["The 0-3 @0", "fox 4-7 @1"])]
#[case::multiplexer(json!({"type": "multiplexer", "filters": ["lowercase", "lowercase, porter_stem"]}), "Foxes run", &["Foxes 0-5 @0", "foxes 0-5 @0", "fox 0-5 @0", "run 6-9 @1"])]
#[case::multiplexer_only(json!({"type": "multiplexer", "filters": ["uppercase", "reverse"], "preserve_original": false}), "fox", &["FOX 0-3 @0", "xof 0-3 @0"])]
#[case::multiplexer_same(json!({"type": "multiplexer", "filters": ["lowercase", "lowercase"]}), "fox", &["fox 0-3 @0"])]
#[case::multiplexer_none(json!({"type": "multiplexer", "filters": []}), "fox", &["fox 0-3 @0"])]
#[tokio::test]
async fn one_filter(#[case] filter: Value, #[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(filtered(&filter, text).await, expected);
}

#[rstest]
#[case::flatten_synonyms(json!([{"type": "synonym_graph", "synonyms": ["ny, new york, big apple pie"]}, "flatten_graph"]), "in ny now", &["in 0-2 @0", "new 3-5 @1", "big 3-5 @1", "ny 3-5 @1 x3", "york 3-5 @2 x2", "apple 3-5 @2", "pie 3-5 @3", "now 6-9 @4"])]
#[case::flatten_parts(json!([{"type": "word_delimiter_graph", "catenate_all": true}, "flatten_graph"]), "wi-fi-4g x", &["wifi4g 0-8 @0 x4", "wi 0-2 @0", "fi 3-5 @1", "4 6-7 @2", "g 7-8 @3", "x 9-10 @4"])]
#[case::stop_after_synonyms(json!([{"type": "synonym_graph", "synonyms": ["ny, the big apple"]}, "stop"]), "in ny now", &["ny 3-5 @1 x3", "big 3-5 @2", "apple 3-5 @3", "now 6-9 @4"])]
#[case::synonyms_after_stop(json!(["stop", {"type": "synonym_graph", "synonyms": ["fox, red fox"]}]), "the fox the dog", &["red 4-7 @0", "fox 4-7 @0 x2", "fox 4-7 @1", "dog 12-15 @3"])]
#[case::synonyms_after_lowercase(json!(["lowercase", {"type": "synonym", "synonyms": ["TV => Television"]}]), "Tv", &["television 0-2 @0"])]
#[case::synonyms_after_stemmer(json!(["porter_stem", {"type": "synonym", "synonyms": ["foxes => dogs"]}]), "fox", &["dog 0-3 @0"])]
#[case::shingles_after_stop(json!(["stop", {"type": "shingle", "filler_token": "*"}]), "fox and the dog", &["fox 0-3 @0", "fox * 0-12 @0 x2", "* dog 12-15 @1 x2", "dog 12-15 @2"])]
#[case::shingles_after_synonyms(json!([{"type": "synonym", "synonyms": ["a, b"]}, "shingle"]), "a c", &["a 0-1 @0", "a b 0-1 @0 x2", "b 0-1 @1", "b c 0-3 @1 x2", "c 2-3 @2"])]
#[case::repeat_stem_once(json!(["keyword_repeat", "porter_stem", "remove_duplicates"]), "foxes run", &["foxes 0-5 @0", "fox 0-5 @0", "run 6-9 @1"])]
#[case::grams_after_grams(json!([{"type": "edge_ngram", "min_gram": 1, "max_gram": 2}, "reverse"]), "fox", &["f 0-3 @0", "of 0-3 @0"])]
#[case::parts_after_stop(json!(["stop", "word_delimiter_graph"]), "the wi-fi and x", &["wi 4-6 @1", "fi 7-9 @2", "x 14-15 @4"])]
#[case::parts_of_marked(json!([{"type": "keyword_marker", "keywords": ["wi-fi"]}, {"type": "word_delimiter_graph", "ignore_keywords": true}]), "wi-fi hi-fi", &["wi-fi 0-5 @0", "hi 6-8 @1", "fi 9-11 @2"])]
#[case::trim_offsets(json!(["trim", {"type": "word_delimiter_graph", "adjust_offsets": false}]), "wi-fi", &["wi 0-5 @0", "fi 0-5 @1"])]
#[case::unique_after_synonyms(json!([{"type": "synonym", "synonyms": ["a, b"]}, {"type": "unique", "only_on_same_position": true}]), "a b", &["a 0-1 @0", "b 0-1 @0", "b 2-3 @1", "a 2-3 @1"])]
#[tokio::test]
async fn filters_in_their_order(
    #[case] filter: Value,
    #[case] text: &str,
    #[case] expected: &[&str],
) {
    assert_eq!(filtered(&filter, text).await, expected);
}

/// `word_delimiter` gives all parts of a word one position after another; `word_delimiter_graph` says what each spans.
#[rstest]
#[case::plain(json!({}), "PowerShot SD500 Wi-Fi O'Neil's", &["Power 0-5 @0", "Shot 5-9 @1", "SD 10-12 @2", "500 12-15 @3", "Wi 16-18 @4", "Fi 19-21 @5", "O 22-23 @6", "Neil 24-28 @7"], &["Power 0-5 @0", "Shot 5-9 @1", "SD 10-12 @2", "500 12-15 @3", "Wi 16-18 @4", "Fi 19-21 @5", "O 22-23 @6", "Neil 24-28 @7"])]
#[case::punctuation_only(json!({}), "a -- b", &["a 0-1 @0", "b 5-6 @1"], &["a 0-1 @0", "b 5-6 @2"])]
#[case::leading(json!({}), "--a-b-- c", &["a 2-3 @0", "b 4-5 @1", "c 8-9 @2"], &["a 2-3 @0", "b 4-5 @1", "c 8-9 @2"])]
#[case::no_parts(json!({"generate_word_parts": false, "generate_number_parts": false}), "ab-12 fox", &["fox 6-9 @1"], &["fox 6-9 @1"])]
#[case::no_word_parts(json!({"generate_word_parts": false}), "ab-12 fox", &["12 3-5 @0", "fox 6-9 @1"], &["12 3-5 @0", "fox 6-9 @1"])]
#[case::no_number_parts(json!({"generate_number_parts": false}), "ab-12 7", &["ab 0-2 @0", "7 6-7 @1"], &["ab 0-2 @0", "7 6-7 @1"])]
#[case::catenate_words(json!({"catenate_words": true}), "wi-fi-12-13", &["wi 0-2 @0", "wifi 0-5 @0", "fi 3-5 @1", "12 6-8 @2", "13 9-11 @3"], &["wifi 0-5 @0 x2", "wi 0-2 @0", "fi 3-5 @1", "12 6-8 @2", "13 9-11 @3"])]
#[case::catenate_numbers(json!({"catenate_numbers": true}), "wi-fi-12-13", &["wi 0-2 @0", "fi 3-5 @1", "12 6-8 @2", "1213 6-11 @2", "13 9-11 @3"], &["wi 0-2 @0", "fi 3-5 @1", "1213 6-11 @2 x2", "12 6-8 @2", "13 9-11 @3"])]
#[case::catenate_all(json!({"catenate_all": true}), "wi-fi-12 fox", &["wi 0-2 @0", "wifi12 0-8 @0", "fi 3-5 @1", "12 6-8 @2", "fox 9-12 @3"], &["wifi12 0-8 @0 x3", "wi 0-2 @0", "fi 3-5 @1", "12 6-8 @2", "fox 9-12 @3"])]
#[case::catenate_each(json!({"catenate_words": true, "catenate_numbers": true, "catenate_all": true}), "a-b-1-2-c", &["a 0-1 @0", "ab 0-3 @0", "ab12c 0-9 @0", "b 2-3 @1", "1 4-5 @2", "12 4-7 @2", "2 6-7 @3", "c 8-9 @4"], &["ab12c 0-9 @0 x5", "ab 0-3 @0 x2", "a 0-1 @0", "b 2-3 @1", "12 4-7 @2 x2", "1 4-5 @2", "2 6-7 @3", "c 8-9 @4"])]
#[case::original(json!({"preserve_original": true}), "Wi-Fi fox -", &["Wi-Fi 0-5 @0", "Wi 0-2 @0", "Fi 3-5 @1", "fox 6-9 @2", "- 10-11 @3"], &["Wi-Fi 0-5 @0 x2", "Wi 0-2 @0", "Fi 3-5 @1", "fox 6-9 @2", "- 10-11 @3"])]
#[case::original_and_all(json!({"preserve_original": true, "catenate_all": true}), "wi-fi 4g", &["wi-fi 0-5 @0", "wi 0-2 @0", "wifi 0-5 @0", "fi 3-5 @1", "4g 6-8 @2", "4 6-7 @2", "4g 6-8 @2", "g 7-8 @3"], &["wi-fi 0-5 @0 x2", "wifi 0-5 @0 x2", "wi 0-2 @0", "fi 3-5 @1", "4g 6-8 @2 x2", "4g 6-8 @2 x2", "4 6-7 @2", "g 7-8 @3"])]
#[case::case_kept(json!({"split_on_case_change": false}), "PowerShot", &["PowerShot 0-9 @0"], &["PowerShot 0-9 @0"])]
#[case::numerics_kept(json!({"split_on_numerics": false}), "SD500 a1b", &["SD500 0-5 @0", "a1b 6-9 @1"], &["SD500 0-5 @0", "a1b 6-9 @1"])]
#[case::possessive_kept(json!({"stem_english_possessive": false}), "O'Neil's", &["O 0-1 @0", "Neil 2-6 @1", "s 7-8 @2"], &["O 0-1 @0", "Neil 2-6 @1", "s 7-8 @2"])]
#[case::protected(json!({"protected_words": ["wi-fi"]}), "wi-fi hi-fi", &["wi-fi 0-5 @0", "hi 6-8 @1", "fi 9-11 @2"], &["wi-fi 0-5 @0", "hi 6-8 @1", "fi 9-11 @2"])]
#[case::type_table(json!({"type_table": ["$ => DIGIT", "% => ALPHA", "\\u002C => DIGIT", "# => LOWER"]}), "$1,000% a#b", &["$1,000 0-6 @0", "% 6-7 @1", "a#b 8-11 @2"], &["$1,000 0-6 @0", "% 6-7 @1", "a#b 8-11 @2"])]
#[case::surrogates(json!({}), "a😀b-c", &["a😀b 0-4 @0", "c 5-6 @1"], &["a😀b 0-4 @0", "c 5-6 @1"])]
#[tokio::test]
async fn parts_of_words(
    #[case] settings: Value,
    #[case] text: &str,
    #[case] plain: &[&str],
    #[case] graph: &[&str],
) {
    let filter = of_type("word_delimiter", &settings);
    assert_eq!(filtered(&filter, text).await, plain);
    let filter = of_type("word_delimiter_graph", &settings);
    assert_eq!(filtered(&filter, text).await, graph);
}

/// `synonym` lets the words of a longer synonym run over those that follow; `synonym_graph` says what each spans.
#[rstest]
#[case::equal(json!({"synonyms": ["laptop, notebook", "tv"]}), "my laptop tv", &["my 0-2 @0", "laptop 3-9 @1", "notebook 3-9 @1", "tv 10-12 @2"], &["my 0-2 @0", "notebook 3-9 @1", "laptop 3-9 @1", "tv 10-12 @2"])]
#[case::replaced(json!({"synonyms": ["tv, telly => television"]}), "a telly set", &["a 0-1 @0", "television 2-7 @1", "set 8-11 @2"], &["a 0-1 @0", "television 2-7 @1", "set 8-11 @2"])]
#[case::longer(json!({"synonyms": ["ny, new york"]}), "in ny now", &["in 0-2 @0", "ny 3-5 @1", "new 3-5 @1", "now 6-9 @2", "york 6-9 @2"], &["in 0-2 @0", "new 3-5 @1", "ny 3-5 @1 x2", "york 3-5 @2", "now 6-9 @3"])]
#[case::shorter(json!({"synonyms": ["ny, new york"]}), "in new york now", &["in 0-2 @0", "new 3-6 @1", "ny 3-11 @1 x2", "york 7-11 @2", "now 12-15 @3"], &["in 0-2 @0", "ny 3-11 @1 x2", "new 3-6 @1", "york 7-11 @2", "now 12-15 @3"])]
#[case::longest_first(json!({"synonyms": ["new => old", "new york => ny"]}), "new york new car", &["ny 0-8 @0", "old 9-12 @1", "car 13-16 @2"], &["ny 0-8 @0", "old 9-12 @1", "car 13-16 @2"])]
#[case::several_lengths(json!({"synonyms": ["ny, new york, big apple pie"]}), "ny x", &["ny 0-2 @0", "new 0-2 @0", "big 0-2 @0", "x 3-4 @1", "york 3-4 @1", "apple 3-4 @1", "pie 3-4 @2"], &["new 0-2 @0", "big 0-2 @0 x2", "ny 0-2 @0 x4", "york 0-2 @1 x3", "apple 0-2 @2", "pie 0-2 @3", "x 3-4 @4"])]
#[case::both_ways(json!({"synonyms": ["a b => c d e", "c => x"]}), "a b c", &["c 0-1 @0", "d 2-3 @1", "e 4-5 @2", "x 4-5 @2"], &["c 0-3 @0", "d 0-3 @1", "e 0-3 @2", "x 4-5 @3"])]
#[case::at_the_end(json!({"synonyms": ["a b c => x"]}), "a b", &["a 0-1 @0", "b 2-3 @1"], &["a 0-1 @0", "b 2-3 @1"])]
#[case::same_twice(json!({"synonyms": ["a => b", "a => b, c"]}), "a", &["b 0-1 @0", "c 0-1 @0"], &["b 0-1 @0", "c 0-1 @0"])]
#[case::not_expanded(json!({"synonyms": ["laptop, notebook, computer"], "expand": false}), "notebook laptop", &["laptop 0-8 @0", "laptop 9-15 @1"], &["laptop 0-8 @0", "laptop 9-15 @1"])]
#[case::escaped(json!({"synonyms": ["a\\,b => c\\=>d"]}), "a,b", &["c=>d 0-3 @0"], &["c=>d 0-3 @0"])]
#[case::comments(json!({"synonyms": ["# a => b", "", "a => c"]}), "a", &["c 0-1 @0"], &["c 0-1 @0"])]
#[case::several_lines(json!({"synonyms": ["a => b\nc => d"]}), "a c", &["b 0-1 @0", "d 2-3 @1"], &["b 0-1 @0", "d 2-3 @1"])]
#[case::wordnet(json!({"format": "wordnet", "synonyms": ["s(100000001,1,'abstain',v,1,0).", "s(100000001,2,'refrain',v,1,0).", "s(100000002,1,'fox',n,1,0)."]}), "abstain fox", &["abstain 0-7 @0", "refrain 0-7 @0", "fox 8-11 @1"], &["refrain 0-7 @0", "abstain 0-7 @0", "fox 8-11 @1"])]
#[case::wordnet_quotes(json!({"format": "wordnet", "synonyms": ["s(100000001,1,'o''clock',v,1,0).", "s(100000001,2,'hour',v,1,0)."]}), "hour", &["hour 0-4 @0", "o'clock 0-4 @0"], &["o'clock 0-4 @0", "hour 0-4 @0"])]
#[tokio::test]
async fn synonyms(
    #[case] settings: Value,
    #[case] text: &str,
    #[case] plain: &[&str],
    #[case] graph: &[&str],
) {
    let filter = of_type("synonym", &settings);
    assert_eq!(filtered(&filter, text).await, plain);
    let filter = of_type("synonym_graph", &settings);
    assert_eq!(filtered(&filter, text).await, graph);
}
