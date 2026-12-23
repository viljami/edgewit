//! The token filters that give at most one token for each, with their settings, in `_analyze`, as OpenSearch 3.10.1 answers
//! them.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::analyzed::places;

#[rstest]
#[case::lowercase(json!("lowercase"), "THE İ Ä", &["the 0-3 @0", "i 4-5 @1", "ä 6-7 @2"])]
#[case::lowercase_greek(json!({"type": "lowercase", "language": "greek"}), "ΆΝΘΡΩΠΟΣ Ab", &["ανθρωποσ 0-8 @0", "ab 9-11 @1"])]
#[case::lowercase_irish(json!({"type": "lowercase", "language": "irish"}), "nAthair tUisce", &["n-athair 0-7 @0", "t-uisce 8-14 @1"])]
#[case::lowercase_turkish(json!({"type": "lowercase", "language": "turkish"}), "IRMAK İZMİR", &["ırmak 0-5 @0", "izmir 6-11 @1"])]
#[case::uppercase(json!("uppercase"), "ab ß ŉ é", &["AB 0-2 @0", "ß 3-4 @1", "ŉ 5-6 @2", "É 7-8 @3"])]
#[case::stop_default(json!("stop"), "a quick fox and the dog", &["quick 2-7 @1", "fox 8-11 @2", "dog 20-23 @5"])]
#[case::stop_words_ignoring_case(json!({"type": "stop", "stopwords": ["and", "is", "the"], "ignore_case": true}), "The fox IS and an", &["fox 4-7 @1", "an 15-17 @4"])]
#[case::stop_named_list(json!({"type": "stop", "stopwords": "_french_"}), "le renard et la vie", &["renard 3-9 @1", "vie 16-19 @4"])]
#[case::stop_named_lists_and_words(json!({"type": "stop", "stopwords": ["_english_", "_finnish_", "fox"]}), "the fox ja dog", &["dog 11-14 @3"])]
#[case::stop_none(json!({"type": "stop", "stopwords": "_none_"}), "the fox", &["the 0-3 @0", "fox 4-7 @1"])]
#[case::keep(json!({"type": "keep", "keep_words": ["one", "two"]}), "One one two three", &["one 4-7 @1", "two 8-11 @2"])]
#[case::keep_words_case(json!({"type": "keep", "keep_words": ["One", "two"], "keep_words_case": true}), "ONE one TWO three", &["ONE 0-3 @0", "one 4-7 @1", "TWO 8-11 @2"])]
#[case::length(json!({"type": "length", "min": 2, "max": 4}), "a ab abcd abcde 😀", &["ab 2-4 @1", "abcd 5-9 @2", "😀 16-18 @4"])]
#[case::limit(json!("limit"), "one two three", &["one 0-3 @0"])]
#[case::limit_count(json!({"type": "limit", "max_token_count": 2, "consume_all_tokens": true}), "one two three", &["one 0-3 @0", "two 4-7 @1"])]
#[case::unique(json!("unique"), "the Fox the fox fox", &["the 0-3 @0", "Fox 4-7 @1", "fox 12-15 @2"])]
#[case::unique_same_position(json!({"type": "unique", "only_on_same_position": true}), "the the", &["the 0-3 @0", "the 4-7 @1"])]
#[case::fingerprint(json!("fingerprint"), "zebra jumps over the resting jumps", &["jumps over resting the zebra 0-34 @0"])]
#[case::fingerprint_separator(json!({"type": "fingerprint", "separator": "+", "max_output_size": 10}), "b a b", &["a+b 0-5 @0"])]
#[case::fingerprint_too_long(json!({"type": "fingerprint", "max_output_size": 5}), "zebra jumps over", &[])]
#[case::truncate(json!("truncate"), "internationalization short", &["internatio 0-20 @0", "short 21-26 @1"])]
#[case::truncate_length(json!({"type": "truncate", "length": 3}), "jumping fox", &["jum 0-7 @0", "fox 8-11 @1"])]
#[case::reverse(json!("reverse"), "jump öä", &["pmuj 0-4 @0", "äö 5-7 @1"])]
#[case::pattern_replace(json!({"type": "pattern_replace", "pattern": "(dog)", "replacement": "watch$1"}), "foxdogdog dog", &["foxwatchdogwatchdog 0-9 @0", "watchdog 10-13 @1"])]
#[case::pattern_replace_first(json!({"type": "pattern_replace", "pattern": "o", "replacement": "0", "all": false}), "foo boo", &["f0o 0-3 @0", "b0o 4-7 @1"])]
#[case::pattern_replace_all_gone(json!({"type": "pattern_replace", "pattern": ".*x.*", "replacement": ""}), "fox dog", &[" 0-3 @0", "dog 4-7 @1"])]
#[case::cjk_bigram(json!("cjk_bigram"), "東京都 x", &["東京都 0-3 @0", "x 4-5 @1"])]
#[case::elision(json!("elision"), "l'avion qu'il aujourd'hui", &["avion 0-7 @0", "il 8-13 @1", "aujourd'hui 14-25 @2"])]
#[case::elision_articles(json!({"type": "elision", "articles": ["l", "m"], "articles_case": true}), "L'avion m’a t'a", &["avion 0-7 @0", "a 8-11 @1", "t'a 12-15 @2"])]
#[case::apostrophe(json!("apostrophe"), "Türkiye'de O’Reilly x", &["Türkiye 0-10 @0", "O 11-19 @1", "x 20-21 @2"])]
#[case::classic(json!("classic"), "The O'Neil's U.S.A.", &["The 0-3 @0", "O'Neil's 4-12 @1", "U.S.A. 13-19 @2"])]
#[case::keyword_marker(json!({"type": "keyword_marker", "keywords": ["jumping"]}), "jumping running", &["jumping 0-7 @0", "running 8-15 @1"])]
#[case::porter_stem(json!("porter_stem"), "jumping foxes happily", &["jump 0-7 @0", "fox 8-13 @1", "happili 14-21 @2"])]
#[case::snowball(json!("snowball"), "jumping foxes generously", &["jump 0-7 @0", "fox 8-13 @1", "generous 14-24 @2"])]
#[case::stemmer_override(json!({"type": "stemmer_override", "rules": ["running, ran => run", "mice=>mouse"]}), "running ran mice cats", &["run 0-7 @0", "run 8-11 @1", "mouse 12-16 @2", "cats 17-21 @3"])]
#[case::keep_types(json!({"type": "keep_types", "types": ["word"]}), "a 1", &["a 0-1 @0", "1 2-3 @1"])]
#[case::keep_types_exclude(json!({"type": "keep_types", "types": ["word"], "mode": "exclude"}), "a 1", &[])]
#[tokio::test]
async fn one_filter(#[case] filter: Value, #[case] text: &str, #[case] expected: &[&str]) {
    let body = json!({"tokenizer": "whitespace", "filter": [filter], "text": text});

    assert_eq!(places("/_analyze", &body).await, expected);
}

#[rstest]
#[case::asciifolding(json!("asciifolding"), "açaí Ærøskøbing straße ﬁ １", &["acai 0-4 @0", "AEroskobing 5-15 @1", "strasse 16-22 @2", "fi 23-24 @3", "1 25-26 @4"])]
#[case::scandinavian_folding(json!("scandinavian_folding"), "blåbærsyltetøj räksmörgås", &["blabarsyltetoj 0-14 @0", "raksmorgas 15-25 @1"])]
#[case::scandinavian_normalization(json!("scandinavian_normalization"), "blåbærsyltetøj räksmörgaas", &["blåbærsyltetøj 0-14 @0", "ræksmørgås 15-26 @1"])]
#[case::german_normalization(json!("german_normalization"), "Häuser schoen weiß", &["Hauser 0-6 @0", "schon 7-13 @1", "weiss 14-18 @2"])]
#[case::serbian_normalization(json!("serbian_normalization"), "ђура Šljiva", &["djura 0-4 @0", "Šljiva 5-11 @1"])]
#[case::arabic_normalization(json!("arabic_normalization"), "مُدَرِّسُونَ آخر", &["مدرسون 0-12 @0", "اخر 13-16 @1"])]
#[case::persian_normalization(json!("persian_normalization"), "های كتاب", &["هاي 0-3 @0", "كتاب 4-8 @1"])]
#[case::hindi_normalization(json!("hindi_normalization"), "अँगरेज़ी हिन्दी", &["अंगरेजि 0-8 @0", "हिंदि 9-15 @1"])]
#[case::bengali_normalization(json!("bengali_normalization"), "ক্ষমা বড়ঁ", &["ক্সমা 0-5 @0", "বড় 6-10 @1"])]
#[case::indic_normalization(json!("indic_normalization"), "अौ ত্\u{200d}", &["औ 0-2 @0", "ৎ 3-6 @1"])]
#[case::sorani_normalization(json!("sorani_normalization"), "كوردي ڵا", &["کوردی 0-5 @0", "ڵا 6-8 @1"])]
#[case::decimal_digit(json!("decimal_digit"), "१२३ ٤٥ x9", &["123 0-3 @0", "45 4-6 @1", "x9 7-9 @2"])]
#[case::cjk_width(json!("cjk_width"), "ｼｰｻｲﾄﾞ ＡＢＣ", &["シーサイド 0-6 @0", "ABC 7-10 @1"])]
#[tokio::test]
async fn filters_that_change_letters(
    #[case] filter: Value,
    #[case] text: &str,
    #[case] expected: &[&str],
) {
    let body = json!({"tokenizer": "whitespace", "filter": [filter], "text": text});

    assert_eq!(places("/_analyze", &body).await, expected);
}

#[rstest]
#[case::marked_words_keep_their_form(json!([{"type": "keyword_marker", "keywords": ["jumping"]}, "porter_stem"]), "jumping running", &["jumping 0-7 @0", "run 8-15 @1"])]
#[case::marked_ignoring_case(json!([{"type": "keyword_marker", "keywords": "Jumping, running", "ignore_case": true}, "porter_stem"]), "jumping RUNNING foxes", &["jumping 0-7 @0", "RUNNING 8-15 @1", "fox 16-21 @2"])]
#[case::marked_pattern(json!([{"type": "keyword_marker", "keywords_pattern": "r.*"}, "porter_stem"]), "jumping running", &["jump 0-7 @0", "running 8-15 @1"])]
#[case::overridden_words_are_marked(json!([{"type": "stemmer_override", "rules": ["running=>runnings"]}, "porter_stem"]), "running jumping", &["runnings 0-7 @0", "jump 8-15 @1"])]
#[case::order_matters_stop_first(json!(["stop", "lowercase"]), "The the fox", &["the 0-3 @0", "fox 8-11 @2"])]
#[case::order_matters_lowercase_first(json!(["lowercase", "stop"]), "The the fox", &["fox 8-11 @2"])]
#[case::limit_after_stop(json!(["stop", "limit"]), "the quick fox", &["quick 4-9 @1"])]
#[case::fingerprint_of_folded(json!(["lowercase", "asciifolding", "fingerprint"]), "Zoë apple zoe", &["apple zoe 0-13 @0"])]
#[case::bigrams_after_width(json!(["cjk_width", "lowercase", "cjk_bigram"]), "ｶﾞｷﾞ ＡＢ", &["ガギ 0-4 @0", "ab 5-7 @1"])]
#[tokio::test]
async fn filters_in_their_order(
    #[case] filter: Value,
    #[case] text: &str,
    #[case] expected: &[&str],
) {
    let body = json!({"tokenizer": "standard", "filter": filter, "text": text});

    assert_eq!(places("/_analyze", &body).await, expected);
}

#[rstest]
#[case::trim(json!([{"type": "trim"}]), "  a b\t", &["a b 0-6 @0"])]
#[case::trim_then_reverse(json!(["trim", "reverse"]), " ab ", &["ba 0-4 @0"])]
#[case::pattern_replace(json!([{"type": "pattern_replace", "pattern": "\\s+", "replacement": " "}]), "a \n b", &["a b 0-5 @0"])]
#[case::truncate_surrogates(json!([{"type": "truncate", "length": 4}]), "ab😀cd", &["ab😀 0-6 @0"])]
#[case::length_counts_utf16(json!([{"type": "length", "max": 3}]), "a😀", &["a😀 0-3 @0"])]
#[tokio::test]
async fn filters_on_the_whole_text(
    #[case] filter: Value,
    #[case] text: &str,
    #[case] expected: &[&str],
) {
    let body = json!({"tokenizer": "keyword", "filter": filter, "text": text});

    assert_eq!(places("/_analyze", &body).await, expected);
}
