//! The definitions in `index.analysis` that OpenSearch 3.10.1 refuses, with its words.
//! <https://docs.opensearch.org/3.10/analyzers/custom-analyzer/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{call::call, index::unique_name};

/// The error of creating an index with `analysis`: `type: reason`, and after each ` | ` the reason of an analyzer that
/// cannot be built.
async fn refused_create(analysis: &Value) -> String {
    let body = json!({"settings": {"analysis": analysis}});
    let (status, answer) = call(
        "PUT",
        &format!("/{}", unique_name("analysis-refused")),
        Some(&body.to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let error = &answer["error"];
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let mut reasons = vec![format!(
        "{}: {}",
        text(&error["type"]),
        text(&error["reason"])
    )];
    if let Some(suppressed) = error["suppressed"].as_array() {
        reasons.extend(suppressed.iter().map(|error| text(&error["reason"])));
    }
    reasons.join(" | ")
}

#[rstest]
#[case::analyzer_without_a_tokenizer(json!({"analyzer": {"my": {"type": "custom"}}}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Custom Analyzer [my] must be configured with a tokenizer")]
#[case::snowball_of_an_unknown_language(json!({"analyzer": {"my": {"type": "snowball", "language": "Lovins"}}}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Invalid stemmer class specified: Lovins")]
#[case::snowball_in_lower_case(json!({"analyzer": {"my": {"type": "snowball", "language": "english"}}}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Invalid stemmer class specified: english")]
#[case::analyzer_with_an_unknown_tokenizer(json!({"analyzer": {"my": {"type": "custom", "tokenizer": "zz"}}}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Custom Analyzer [my] failed to find tokenizer under name [zz]")]
#[case::analyzer_with_an_unknown_filter(json!({"analyzer": {"my": {"type": "custom", "tokenizer": "standard", "filter": "zz"}}}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Custom Analyzer [my] failed to find filter under name [zz]")]
#[case::analyzer_with_an_unknown_char_filter(json!({"analyzer": {"my": {"type": "custom", "tokenizer": "standard", "char_filter": ["zz"]}}}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Custom Analyzer [my] failed to find char_filter under name [zz]")]
#[case::analyzer_with_a_filter_that_needs_settings(json!({"analyzer": {"my": {"type": "custom", "tokenizer": "standard", "filter": ["lowercase", "keep"]}}}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Custom Analyzer [my] failed to find filter under name [keep]")]
#[case::two_analyzers_that_fail(json!({"analyzer": {"a": {"type": "custom"}, "b": {"type": "custom", "tokenizer": "zz"}}}), "illegal_argument_exception: Failed to build analyzers: [a, b] | [a] Custom Analyzer [a] must be configured with a tokenizer | [b] Custom Analyzer [b] failed to find tokenizer under name [zz]")]
#[case::analyzer_of_an_unknown_type(json!({"analyzer": {"my": {"type": "zz"}}}), "illegal_argument_exception: Unknown analyzer type [zz] for [my]")]
#[case::analyzer_without_type_and_tokenizer(json!({"analyzer": {"my": {"filter": ["lowercase"]}}}), "illegal_argument_exception: analyzer [my] must specify either an analyzer type, or a tokenizer")]
#[case::analyzer_with_an_underscore(json!({"analyzer": {"_my": {"type": "standard"}}}), "illegal_argument_exception: analyzer name must not start with '_'. got \"_my\"")]
#[case::analyzer_that_is_no_object(json!({"analyzer": {"my": "x"}}), "settings_exception: Failed to get setting group for [index.analysis.analyzer.] setting prefix and setting [index.analysis.analyzer.my] because of a missing '.'")]
#[case::gap_that_is_no_number(json!({"analyzer": {"my": {"type": "custom", "tokenizer": "standard", "position_increment_gap": "x"}}}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Failed to parse int setting [position_increment_gap] with value [x]")]
#[case::standard_analyzer_with_length_0(json!({"analyzer": {"my": {"type": "standard", "max_token_length": 0}}}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] maxTokenLength must be greater than zero")]
#[case::standard_analyzer_with_length_x(json!({"analyzer": {"my": {"type": "standard", "max_token_length": "x"}}}), "settings_exception: Failed to parse int setting [max_token_length] with value [x]")]
#[case::unused_filter_of_an_unknown_type(json!({"filter": {"f": {"type": "zz"}}}), "illegal_argument_exception: Unknown filter type [zz] for [f]")]
#[tokio::test]
async fn analyzers(#[case] analysis: Value, #[case] expected: &str) {
    assert_eq!(refused_create(&analysis).await, expected);
}

#[rstest]
#[case::filter_of_an_unknown_type(json!({"type": "zz"}), "illegal_argument_exception: Unknown filter type [zz] for [it]")]
#[case::filter_without_a_type(json!({"min": 1}), "illegal_argument_exception: filter [it] must specify either an analyzer type, or a tokenizer")]
#[case::length_that_is_no_number(json!({"type": "length", "min": "x"}), "settings_exception: Failed to parse int setting [min] with value [x]")]
#[case::length_below_0(json!({"type": "length", "min": -1}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] minimum length must be greater than or equal to zero")]
#[case::length_max_below_min(json!({"type": "length", "min": 5, "max": 2}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] maximum length must not be greater than minimum length")]
#[case::truncate_without_length(json!({"type": "truncate"}), "illegal_argument_exception: length parameter must be provided")]
#[case::min_hash_of_no_hashes(json!({"type": "min_hash", "hash_count": 0}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] hashCount must be greater than zero")]
#[case::min_hash_of_no_buckets(json!({"type": "min_hash", "bucket_count": 0}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] bucketCount must be greater than zero")]
#[case::min_hash_of_empty_sets(json!({"type": "min_hash", "hash_set_size": -1}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] hashSetSize must be greater than zero")]
#[case::min_hash_of_too_many(json!({"type": "min_hash", "hash_count": 33}), "illegal_argument_exception: [min_hash] hash_count * bucket_count * hash_set_size must be less than or equal to: [16384] but was [16896]")]
#[case::min_hash_of_a_word(json!({"type": "min_hash", "bucket_count": "x"}), "settings_exception: Failed to parse int setting [bucket_count] with value [x]")]
#[case::hunspell_without_a_locale(json!({"type": "hunspell"}), "illegal_argument_exception: The 'locale' parameter is required for hunspell token filter. Set it to the hunspell dictionary locale (e.g., 'en_US').")]
#[case::hunspell_in_another_folder(json!({"type": "hunspell", "locale": "../en"}), "illegal_argument_exception: Invalid locale: [../en]. Only alphanumeric characters, hyphens, and underscores are allowed.")]
#[case::hunspell_that_ends_with_a_sign(json!({"type": "hunspell", "lang": "en_"}), "illegal_argument_exception: Invalid locale: [en_]. Only alphanumeric characters, hyphens, and underscores are allowed.")]
#[case::hunspell_of_no_name(json!({"type": "hunspell", "language": ""}), "illegal_argument_exception: Invalid locale: value cannot be null or empty.")]
#[case::hunspell_path_without_a_locale(json!({"type": "hunspell", "ref_path": "my/words"}), "illegal_argument_exception: When using ref_path, the 'locale' parameter is required for hunspell token filter")]
#[case::hunspell_path_from_the_root(json!({"type": "hunspell", "ref_path": "/my", "locale": "en"}), "illegal_argument_exception: Invalid ref_path: [/my]. Only alphanumeric characters, hyphens, underscores, and forward slashes are allowed.")]
#[case::hunspell_path_with_dots(json!({"type": "hunspell", "ref_path": "my/../x", "locale": "en"}), "illegal_argument_exception: Invalid ref_path: [my/../x]. Only alphanumeric characters, hyphens, underscores, and forward slashes are allowed.")]
#[case::hunspell_updateable_or_not(json!({"type": "hunspell", "locale": "zz", "updateable": "x"}), "illegal_argument_exception: Failed to parse value [x] as only [true] or [false] are allowed.")]
#[case::limit_of_0(json!({"type": "limit", "max_token_count": 0}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] maxTokenCount must be greater than zero")]
#[case::keep_types_without_types(json!({"type": "keep_types"}), "illegal_argument_exception: keep_types requires `types` to be configured")]
#[case::keep_types_mode(json!({"type": "keep_types", "types": ["a"], "mode": "x"}), "illegal_argument_exception: `keep_types` tokenfilter mode can only be [include] or [exclude] but was [x].")]
#[case::keep_without_words(json!({"type": "keep"}), "illegal_argument_exception: keep requires either `keep_words` or `keep_words_path` to be configured")]
#[case::stemmer_of_an_unknown_language(json!({"type": "stemmer", "language": "zz"}), "illegal_argument_exception: Invalid stemmer class specified: Zz")]
#[case::snowball_of_an_unknown_language(json!({"type": "snowball", "language": "zz"}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Invalid stemmer class specified: Zz")]
#[case::lowercase_of_an_unknown_language(json!({"type": "lowercase", "language": "zz"}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] language [zz] not support for lower case")]
#[case::stop_flag_that_is_no_boolean(json!({"type": "stop", "ignore_case": "x"}), "illegal_argument_exception: Failed to parse value [x] as only [true] or [false] are allowed.")]
#[case::elision_without_articles(json!({"type": "elision"}), "illegal_argument_exception: elision filter requires [articles] or [articles_path] setting")]
#[case::keyword_marker_without_words(json!({"type": "keyword_marker"}), "illegal_argument_exception: keyword filter requires either `keywords`, `keywords_path`, or `keywords_pattern` to be configured")]
#[case::keyword_marker_with_both(json!({"type": "keyword_marker", "keywords": ["a"], "keywords_pattern": "b"}), "illegal_argument_exception: cannot specify both `keywords_pattern` and `keywords` or `keywords_path`")]
#[case::stemmer_override_without_rules(json!({"type": "stemmer_override"}), "illegal_argument_exception: stemmer override filter requires either `rules` or `rules_path` to be configured")]
#[case::fingerprint_separator(json!({"type": "fingerprint", "separator": "ab"}), "illegal_argument_exception: Setting [separator] must be a single, non-null character. [ab] was provided.")]
#[case::pattern_replace_without_a_pattern(json!({"type": "pattern_replace"}), "illegal_argument_exception: pattern is missing for [it] token filter of type 'pattern_replace'")]
#[tokio::test]
async fn filters(#[case] filter: Value, #[case] expected: &str) {
    let analysis = json!({
        "filter": {"it": filter},
        "analyzer": {"my": {"tokenizer": "standard", "filter": ["it"]}},
    });

    assert_eq!(refused_create(&analysis).await, expected);
}

/// Edgewit adds the reason as the cause; OpenSearch has it in its log.
#[rstest]
#[case::by_locale(json!({"locale": "zz_ZZ"}), "locale: zz_ZZ")]
#[case::in_a_folder(json!({"locale": "zz", "ref_path": "my/words"}), "ref_path [my/words] locale [zz]")]
#[case::before_the_other_settings(json!({"locale": "zz", "dedup": "x"}), "locale: zz")]
#[tokio::test]
async fn hunspell_without_its_dictionary(#[case] mut filter: Value, #[case] which: &str) {
    filter["type"] = json!("hunspell");
    let body = json!({"settings": {"analysis": {"filter": {"it": filter}}}});
    let path = format!("/{}", unique_name("analysis-hunspell"));
    let (status, answer) = call("PUT", &path, Some(&body.to_string())).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");
    assert_eq!(
        answer["error"]["root_cause"],
        json!([{
            "type": "illegal_state_exception",
            "reason": format!("Failed to load hunspell dictionary for {which}"),
        }])
    );
}

/// Lists in files: neither server has these. Edgewit adds the path as the cause; OpenSearch has it in its log.
#[rstest]
#[case::stop(json!({"type": "stop", "stopwords_path": "no.txt"}), "IOException while reading stopwords_path: file not readable")]
#[case::keep(json!({"type": "keep", "keep_words_path": "no.txt"}), "IOException while reading keep_words_path: file not readable")]
#[case::keep_with_both(json!({"type": "keep", "keep_words_path": "no.txt", "keep_words": ["a"]}), "keep requires either `keep_words` or `keep_words_path` to be configured")]
#[case::keywords(json!({"type": "keyword_marker", "keywords_path": "no.txt"}), "IOException while reading keywords_path: file not readable")]
#[case::keywords_and_a_pattern(json!({"type": "keyword_marker", "keywords_path": "no.txt", "keywords_pattern": "a"}), "cannot specify both `keywords_pattern` and `keywords` or `keywords_path`")]
#[case::articles(json!({"type": "elision", "articles_path": "no.txt"}), "IOException while reading articles_path: file not readable")]
#[case::common_words(json!({"type": "common_grams", "common_words_path": "no.txt"}), "IOException while reading common_words_path: file not readable")]
#[case::stems(json!({"type": "stemmer_override", "rules_path": "no.txt"}), "IOException while reading rules_path: file not readable")]
#[case::parts(json!({"type": "dictionary_decompounder", "word_list_path": "no.txt"}), "IOException while reading word_list_path: file not readable")]
#[case::hyphens(json!({"type": "hyphenation_decompounder", "word_list": ["a"], "hyphenation_patterns_path": "no.xml"}), "Exception while reading hyphenation_patterns_path.")]
#[case::hyphens_without_a_file(json!({"type": "hyphenation_decompounder", "word_list": ["a"]}), "hyphenation_patterns_path is a required setting.")]
#[case::hyphens_without_words(json!({"type": "hyphenation_decompounder", "hyphenation_patterns_path": "no.xml"}), "word_list must be provided for [it], either as a path to a file, or directly")]
#[case::hyphens_and_a_wrong_flag(json!({"type": "hyphenation_decompounder", "word_list": ["a"], "no_sub_matches": "x"}), "Failed to parse value [x] as only [true] or [false] are allowed.")]
#[case::letters(json!({"type": "word_delimiter", "type_table_path": "no.txt"}), "IOException while reading type_table_path: file not readable")]
#[case::words_to_leave(json!({"type": "word_delimiter_graph", "protected_words_path": "no.txt"}), "IOException while reading protected_words_path: file not readable")]
#[case::synonyms(json!({"type": "synonym", "synonyms_path": "no.txt"}), "Failed to build analyzers: [my] | [my] IOException while reading synonyms_path_path: file not readable")]
#[case::synonyms_beside_a_list(json!({"type": "synonym_graph", "synonyms_path": "no.txt", "synonyms": ["a, b"]}), "Failed to build analyzers: [my] | [my] IOException while reading synonyms_path: file not readable")]
#[case::outside(json!({"type": "stop", "stopwords_path": "a/../../no.txt"}), "Resource path must be inside config directory: a/../../no.txt")]
#[tokio::test]
async fn files(#[case] filter: Value, #[case] expected: &str) {
    let analysis = json!({
        "filter": {"it": filter},
        "analyzer": {"my": {"tokenizer": "standard", "filter": ["it"]}},
    });

    let expected = format!("illegal_argument_exception: {expected}");
    assert_eq!(refused_create(&analysis).await, expected);
}

#[rstest]
#[case::mappings(json!({"char_filter": {"it": {"type": "mapping", "mappings_path": "no.txt"}}}), "mappings_path")]
#[case::analyzer(json!({"analyzer": {"my": {"type": "english", "stopwords_path": "no.txt"}}}), "stopwords_path")]
#[tokio::test]
async fn files_of_others(#[case] analysis: Value, #[case] setting: &str) {
    let expected = format!(
        "illegal_argument_exception: IOException while reading {setting}: file not readable"
    );
    assert_eq!(refused_create(&analysis).await, expected);
}

#[rstest]
#[case::tokenizer_of_an_unknown_type(json!({"type": "zz"}), "illegal_argument_exception: Unknown tokenizer type [zz] for [it]")]
#[case::tokenizer_without_a_type(json!({"max": 1}), "illegal_argument_exception: tokenizer [it] must specify either an analyzer type, or a tokenizer")]
#[case::ngram_too_far_apart(json!({"type": "ngram", "min_gram": 1, "max_gram": 5}), "illegal_argument_exception: The difference between max_gram and min_gram in NGram Tokenizer must be less than or equal to: [1] but was [4]. This limit can be set by changing the [index.max_ngram_diff] index level setting.")]
#[case::ngram_min_above_max(json!({"type": "edge_ngram", "min_gram": 3, "max_gram": 2}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] minGram must not be greater than maxGram")]
#[case::ngram_min_0(json!({"type": "ngram", "min_gram": 0, "max_gram": 1}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] minGram must be greater than zero")]
#[case::ngram_token_chars(json!({"type": "ngram", "token_chars": ["zz"]}), "illegal_argument_exception: Unknown token type: 'zz', must be one of [symbol, private_use, paragraph_separator, start_punctuation, unassigned, enclosing_mark, connector_punctuation, letter_number, other_number, math_symbol, lowercase_letter, space_separator, surrogate, initial_quote_punctuation, decimal_digit_number, digit, other_punctuation, dash_punctuation, currency_symbol, non_spacing_mark, custom, format, modifier_letter, control, uppercase_letter, other_symbol, end_punctuation, modifier_symbol, other_letter, line_separator, titlecase_letter, letter, punctuation, combining_spacing_mark, final_quote_punctuation, whitespace]")]
#[case::pattern_without_the_group(json!({"type": "pattern", "pattern": "a", "group": 2}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] invalid group specified: pattern only has: 0 capturing groups")]
#[case::path_delimiter(json!({"type": "path_hierarchy", "delimiter": "ab"}), "illegal_argument_exception: delimiter must be a one char value")]
#[case::classic_length_0(json!({"type": "classic", "max_token_length": 0}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] maxTokenLength must be greater than zero")]
#[case::url_length_0(json!({"type": "uax_url_email", "max_token_length": 0}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] maxTokenLength must be greater than zero")]
#[case::url_length_over_the_most(json!({"type": "uax_url_email", "max_token_length": 1_048_577}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] maxTokenLength may not exceed 1048576")]
#[case::ngram_old_name(json!({"type": "nGram"}), "illegal_argument_exception: The [nGram] tokenizer name was deprecated pre 1.0. Please change the tokenizer name to [ngram] for indices created in versions 3.0 or higher instead.")]
#[tokio::test]
async fn tokenizers(#[case] tokenizer: Value, #[case] expected: &str) {
    let analysis = json!({
        "tokenizer": {"it": tokenizer},
        "analyzer": {"my": {"tokenizer": "it"}},
    });

    assert_eq!(refused_create(&analysis).await, expected);
}

#[rstest]
#[case::char_filter_of_an_unknown_type(json!({"type": "zz"}), "illegal_argument_exception: Unknown char_filter type [zz] for [it]")]
#[case::char_filter_without_a_type(json!({"a": 1}), "illegal_argument_exception: char_filter [it] must specify either an analyzer type, or a tokenizer")]
#[case::mapping_without_mappings(json!({"type": "mapping"}), "illegal_argument_exception: mapping requires either `mappings` or `mappings_path` to be configured")]
#[case::mapping_twice(json!({"type": "mapping", "mappings": ["a=>b", "a=>c"]}), "illegal_argument_exception: match \"a\" was already added")]
#[case::char_filter_without_a_pattern(json!({"type": "pattern_replace"}), "illegal_argument_exception: pattern is missing for [it] char filter of type 'pattern_replace'")]
#[tokio::test]
async fn char_filters(#[case] char_filter: Value, #[case] expected: &str) {
    let analysis = json!({
        "char_filter": {"it": char_filter},
        "analyzer": {"my": {"tokenizer": "standard", "char_filter": ["it"]}},
    });

    assert_eq!(refused_create(&analysis).await, expected);
}

#[rstest]
#[case::ngram_too_far_apart(json!({"type": "ngram", "min_gram": 1, "max_gram": 3}), "illegal_argument_exception: The difference between max_gram and min_gram in NGram Tokenizer must be less than or equal to: [1] but was [2]. This limit can be set by changing the [index.max_ngram_diff] index level setting.")]
#[case::ngram_min_0(json!({"type": "ngram", "min_gram": 0, "max_gram": 1}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] minGram must be greater than zero")]
#[case::edge_ngram_min_above_max(json!({"type": "edge_ngram", "min_gram": 3, "max_gram": 2}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] minGram must not be greater than maxGram")]
#[case::edge_ngram_side(json!({"type": "edge_ngram", "side": "zz"}), "illegal_argument_exception: invalid side: zz")]
#[case::edge_ngram_old_name(json!({"type": "edgeNGram"}), "illegal_argument_exception: The [edgeNGram] tokenizer name was deprecated pre 1.0. Please change the tokenizer name to [edge_ngram] for indices created in versions 3.0 or higher instead.")]
#[case::shingle_too_far_apart(json!({"type": "shingle", "min_shingle_size": 2, "max_shingle_size": 6}), "illegal_argument_exception: In Shingle TokenFilter the difference between max_shingle_size and min_shingle_size (and +1 if outputting unigrams) must be less than or equal to: [3] but was [5]. This limit can be set by changing the [index.max_shingle_diff] index level setting.")]
#[case::shingle_max_below_min(json!({"type": "shingle", "min_shingle_size": 5, "max_shingle_size": 4}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Min shingle size must be <= max shingle size")]
#[case::shingle_max_1(json!({"type": "shingle", "max_shingle_size": 1}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Max shingle size must be >= 2")]
#[case::shingle_min_1(json!({"type": "shingle", "min_shingle_size": 1}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Min shingle size must be >= 2")]
#[case::pattern_capture_without_patterns(json!({"type": "pattern_capture"}), "illegal_argument_exception: required setting 'patterns' is missing for token filter [it]")]
#[case::common_grams_without_words(json!({"type": "common_grams"}), "illegal_argument_exception: missing or empty [common_words] or [common_words_path] configuration for common_grams token filter")]
#[case::word_delimiter_flag(json!({"type": "word_delimiter", "catenate_all": "x"}), "illegal_argument_exception: Failed to parse value [x] as only [true] or [false] are allowed.")]
#[case::synonym_without_rules(json!({"type": "synonym"}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] synonym requires either `synonyms` or `synonyms_path` to be configured")]
#[case::synonym_graph_without_rules(json!({"type": "synonym_graph"}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] synonym requires either `synonyms` or `synonyms_path` to be configured")]
#[case::synonym_two_arrows(json!({"type": "synonym", "synonyms": ["a => b => c"]}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Failed to build synonyms")]
#[case::synonym_of_nothing(json!({"type": "synonym", "synonyms": ["a, ."]}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Failed to build synonyms")]
#[case::synonym_wordnet(json!({"type": "synonym", "format": "wordnet", "synonyms": ["a, b"]}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Failed to build synonyms")]
#[case::synonym_expand(json!({"type": "synonym", "synonyms": ["a, b"], "expand": "x"}), "illegal_argument_exception: Failed to parse value [x] as only [true] or [false] are allowed.")]
#[case::multiplexer_unknown_filter(json!({"type": "multiplexer", "filters": ["zz"]}), "illegal_argument_exception: Failed to build analyzers: [my] | [my] Multiplexing filter [it] refers to undefined tokenfilter [zz]")]
#[case::keyword_repeat_needs_no_definition(json!({"type": "keyword_repeat"}), "illegal_argument_exception: Unknown filter type [keyword_repeat] for [it]")]
#[tokio::test]
async fn filters_that_give_several_tokens(#[case] filter: Value, #[case] expected: &str) {
    let analysis = json!({
        "filter": {"it": filter},
        "analyzer": {"my": {"tokenizer": "standard", "filter": ["it"]}},
    });

    assert_eq!(refused_create(&analysis).await, expected);
}

/// The rules of `synonym` are read with the filters before it, which must give one token for each word.
#[rstest]
#[case::synonyms_after_grams(
    "grams",
    "illegal_argument_exception: Failed to build analyzers: [my] | [my] Token filter [grams] cannot be used to parse synonyms"
)]
#[case::synonyms_after_shingles(
    "shingles",
    "illegal_argument_exception: Failed to build analyzers: [my] | [my] Token filter [shingles] cannot be used to parse synonyms"
)]
#[case::synonyms_after_parts(
    "parts",
    "illegal_argument_exception: Failed to build analyzers: [my] | [my] Token filter [parts] cannot be used to parse synonyms"
)]
#[case::synonyms_after_a_graph(
    "graph",
    "illegal_argument_exception: Failed to build analyzers: [my] | [my] Token filter [graph] cannot be used to parse synonyms"
)]
#[case::synonyms_after_several(
    "several",
    "illegal_argument_exception: Failed to build analyzers: [my] | [my] Token filter [several] cannot be used to parse synonyms"
)]
#[case::synonyms_after_repeat(
    "keyword_repeat",
    "illegal_argument_exception: Failed to build analyzers: [my] | [my] Token filter [keyword_repeat] cannot be used to parse synonyms"
)]
#[case::synonyms_after_common(
    "common",
    "illegal_argument_exception: Failed to build analyzers: [my] | [my] Token filter [common] cannot be used to parse synonyms"
)]
#[case::synonyms_after_stop(
    "stops",
    "illegal_argument_exception: Failed to build analyzers: [my] | [my] Failed to build synonyms"
)]
#[case::synonyms_after_fingerprint(
    "fingerprint",
    "illegal_argument_exception: Failed to build analyzers: [my] | [my] Token filter [fingerprint] cannot be used to parse synonyms"
)]
#[tokio::test]
async fn synonyms_after_another_filter(#[case] before: &str, #[case] expected: &str) {
    let analysis = json!({
        "filter": {
            "grams": {"type": "edge_ngram", "max_gram": 2},
            "shingles": {"type": "shingle"},
            "parts": {"type": "word_delimiter"},
            "graph": {"type": "word_delimiter_graph"},
            "several": {"type": "multiplexer", "filters": ["lowercase"]},
            "common": {"type": "common_grams", "common_words": ["a"]},
            "stops": {"type": "stop", "stopwords": ["a"]},
            "captures": {"type": "pattern_capture", "patterns": ["a"]},
            "ascii": {"type": "asciifolding", "preserve_original": true},
            "syn": {"type": "synonym", "synonyms": ["a, b"]},
        },
        "analyzer": {"my": {"tokenizer": "standard", "filter": [before, "syn"]}},
    });

    assert_eq!(refused_create(&analysis).await, expected);
}
