//! `_analyze` answers, against what OpenSearch 3.10.1 answered for the same requests.

use rstest::rstest;
use serde_json::{Value, json};

use super::analyze;
use crate::{analysis::request::parse, mapping::Mappings};

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "t": {"type": "text", "analyzer": "whitespace"},
        "k": {"type": "keyword"},
        "n": {"type": "long"},
        "v": {"type": "version"},
    }}))
    .expect("mappings")
}

fn answer(body: &Value, indexed: bool) -> Result<Value, String> {
    let request = parse(body.to_string().as_bytes(), indexed).map_err(|e| e.reason.clone())?;
    let mappings = mappings();
    analyze(&request, indexed.then_some(&mappings)).map_err(|e| e.reason)
}

/// `(token, start, end, type, position)` of each token.
fn tokens(body: &Value, indexed: bool) -> Vec<(String, u64, u64, String, u64)> {
    let answer = answer(body, indexed).expect("answers");
    answer["tokens"]
        .as_array()
        .expect("tokens")
        .iter()
        .map(|t| {
            (
                t["token"].as_str().unwrap_or_default().to_owned(),
                t["start_offset"].as_u64().unwrap_or_default(),
                t["end_offset"].as_u64().unwrap_or_default(),
                t["type"].as_str().unwrap_or_default().to_owned(),
                t["position"].as_u64().unwrap_or_default(),
            )
        })
        .collect()
}

fn t(
    token: &str,
    start: u64,
    end: u64,
    kind: &str,
    position: u64,
) -> (String, u64, u64, String, u64) {
    (token.to_owned(), start, end, kind.to_owned(), position)
}

#[test]
fn texts_continue_each_others_offsets_and_positions() {
    let body = json!({"analyzer": "standard", "text": ["Hello x𝄞y ☺", "Second"]});
    assert_eq!(
        tokens(&body, false),
        [
            t("hello", 0, 5, "<ALPHANUM>", 0),
            t("x", 6, 7, "<ALPHANUM>", 1),
            t("y", 9, 10, "<ALPHANUM>", 2),
            t("☺", 11, 12, "<EMOJI>", 3),
            t("second", 13, 19, "<ALPHANUM>", 4),
        ]
    );
}

#[rstest]
#[case::global_named(json!({"analyzer": "standard", "text": ["a", "b"]}), false, 1)]
#[case::index_named(json!({"analyzer": "standard", "text": ["a", "b"]}), true, 101)]
#[case::index_default(json!({"text": ["a", "b"]}), true, 101)]
#[case::text_field(json!({"field": "t", "text": ["a", "b"]}), true, 101)]
#[case::keyword_field(json!({"field": "k", "text": ["a", "b"]}), true, 1)]
#[case::custom(json!({"tokenizer": "keyword", "text": ["a", "b"]}), false, 101)]
fn the_gap_between_texts_follows_the_analyzer(
    #[case] body: Value,
    #[case] indexed: bool,
    #[case] second: u64,
) {
    assert_eq!(tokens(&body, indexed)[1].4, second);
}

#[test]
fn stop_words_leave_gaps_that_carry_into_the_next_text() {
    let body = json!({"tokenizer": "whitespace", "filter": [{"type": "stop", "stopwords": ["the", "a"], "ignore_case": true}],
                      "text": ["The A an", "x the"]});
    assert_eq!(
        tokens(&body, false),
        [t("an", 6, 8, "word", 2), t("x", 9, 10, "word", 103)]
    );
}

#[test]
fn a_normalizer_keeps_the_text_whole() {
    let body = json!({"filter": ["lowercase"], "text": ["A b", "C"]});
    assert_eq!(
        tokens(&body, false),
        [t("a b", 0, 3, "word", 0), t("c", 4, 5, "word", 101)]
    );
}

#[test]
fn explain_shows_each_stage() {
    let body = json!({"tokenizer": {"type": "whitespace"}, "filter": ["lowercase"], "explain": true, "text": "Ab"});
    let token = |text: &str, bytes: &str| {
        json!({"token": text, "start_offset": 0, "end_offset": 2, "type": "word", "position": 0,
               "bytes": bytes, "positionLength": 1, "termFrequency": 1})
    };
    assert_eq!(
        answer(&body, false),
        Ok(json!({"detail": {
            "custom_analyzer": true,
            "charfilters": [],
            "tokenizer": {"name": "__anonymous__whitespace", "tokens": [token("Ab", "[41 62]")]},
            "tokenfilters": [{"name": "lowercase", "tokens": [token("ab", "[61 62]")]}],
        }}))
    );
}

#[test]
fn explain_of_a_named_analyzer_shows_only_the_attributes_asked_for() {
    let body = json!({"explain": true, "attributes": ["bytes"], "text": "A"});
    assert_eq!(
        answer(&body, true),
        Ok(
            json!({"detail": {"custom_analyzer": false, "analyzer": {"name": "default", "tokens": [
                {"token": "a", "start_offset": 0, "end_offset": 1, "type": "<ALPHANUM>", "position": 0, "bytes": "[61]"},
            ]}}})
        )
    );
}

#[rstest]
#[case(json!({"analyzer": "nope", "text": "a"}), false, "failed to find global analyzer [nope]")]
#[case(json!({"analyzer": "nope", "text": "a"}), true, "failed to find analyzer [nope]")]
#[case(json!({"tokenizer": "nope", "text": "a"}), false, "failed to find global tokenizer under [nope]")]
#[case(json!({"tokenizer": "nope", "text": "a"}), true, "failed to find tokenizer under [nope]")]
#[case(json!({"tokenizer": {"type": "nope"}, "text": "a"}), true, "failed to find global tokenizer under [nope]")]
#[case(json!({"tokenizer": "standard", "filter": ["nope"], "text": "a"}), false, "failed to find global filter under [nope]")]
#[case(json!({"tokenizer": {"nope": 1}, "text": "a"}), false, r#"Missing [type] setting for anonymous tokenizer: {"nope":"1"}"#)]
#[case(json!({"tokenizer": {"type": "standard", "max_token_length": 0}, "text": "a"}), false,
    "maxTokenLength must be greater than zero")]
#[case(json!({"tokenizer": {"type": "standard", "max_token_length": 2_000_000}, "text": "a"}), false,
    "maxTokenLength may not exceed 1048576")]
#[case(json!({"tokenizer": {"type": "whitespace", "max_token_length": 0}, "text": "a"}), false,
    "maxTokenLen must be greater than 0 and less than 1048576 passed: 0")]
#[case(json!({"tokenizer": {"type": "standard", "max_token_length": 1.5}, "text": "a"}), false,
    "Failed to parse int setting [max_token_length] with value [1.5]")]
#[case(json!({"filter": ["uppercase", "stop"], "text": "a"}), false, "Custom normalizer may not use filter [stop]")]
#[case(json!({"filter": [{"type": "stop"}], "text": "a"}), false, "Custom normalizer may not use filter [__anonymous__stop]")]
#[case(json!({"field": "t", "text": "a"}), false, "analysis based on a specific field requires an index")]
#[case(json!({"field": "n", "text": "a"}), true,
    "Can't process field [n], Analysis requests are only supported on tokenized fields")]
#[case(json!({"field": "v", "text": "a"}), true,
    "Can't process field [v], Analysis requests are only supported on tokenized fields")]
#[case(json!({"tokenizer": {"type": "classic", "max_token_length": 0}, "text": "a"}), false,
    "maxTokenLength must be greater than zero")]
#[case(json!({"tokenizer": {"type": "uax_url_email", "max_token_length": 1_048_577}, "text": "a"}), false,
    "maxTokenLength may not exceed 1048576")]
#[case(json!({"tokenizer": "keyword", "filter": [{"type": "condition"}], "text": "a"}), false,
    "must specify either [source] for an inline script or [id] for a stored script")]
#[case(json!({"char_filter": ["nope"], "text": "a"}), false, "failed to find global char_filter under [nope]")]
fn refused_as_opensearch_refuses_or_as_not_supported(
    #[case] body: Value,
    #[case] indexed: bool,
    #[case] reason: &str,
) {
    assert_eq!(answer(&body, indexed), Err(reason.to_owned()));
}

#[test]
fn a_field_without_a_mapping_uses_the_default_analyzer() {
    let body = json!({"field": "missing", "text": "A b"});
    assert_eq!(
        tokens(&body, true),
        [t("a", 0, 1, "<ALPHANUM>", 0), t("b", 2, 3, "<ALPHANUM>", 1)]
    );
}

/// Lucene's `keyword` attribute is there once a filter reads it, also one inside a `multiplexer`.
#[rstest]
#[case::stemmed("lowercase, porter_stem", json!(false))]
#[case::changed("lowercase", Value::Null)]
fn explain_shows_the_attributes_that_filters_read(#[case] filters: &str, #[case] keyword: Value) {
    let body = json!({
        "tokenizer": "whitespace", "explain": true, "text": "Foxes",
        "filter": [{"type": "multiplexer", "filters": [filters], "preserve_original": false}],
    });

    let answer = answer(&body, false).unwrap();

    let token = &answer["detail"]["tokenfilters"][0]["tokens"][0];
    assert_eq!(token["keyword"], keyword, "{token}");
}

/// A token has a `payload`, or `null`, once a filter sets them, and `char_group` has a `termFrequency` only then.
#[rstest]
#[case::neither("lowercase", &[], None, None)]
#[case::payload("delimited_payload", &[], Some(json!("[3f 80 0 0]")), None)]
#[case::payload_before("delimited_payload", &["lowercase"], Some(json!("[3f 80 0 0]")), None)]
#[case::kind("type_as_payload", &[], Some(json!("[77 6f 72 64]")), None)]
#[case::frequency("delimited_term_freq", &[], None, Some(json!(1)))]
fn explain_shows_what_filters_set(
    #[case] filter: &str,
    #[case] after: &[&str],
    #[case] payload: Option<Value>,
    #[case] frequency: Option<Value>,
) {
    let mut filters = vec![filter];
    filters.extend(after);
    let body = json!({
        "tokenizer": {"type": "char_group", "tokenize_on_chars": ["whitespace"]}, "explain": true,
        "filter": filters, "text": "a|1",
    });

    let answer = answer(&body, false).unwrap();

    let stages = answer["detail"]["tokenfilters"].as_array().unwrap();
    let token = &stages.last().unwrap()["tokens"][0];
    assert_eq!(token.get("payload"), payload.as_ref());
    assert_eq!(token.get("termFrequency"), frequency.as_ref());
    let token = &answer["detail"]["tokenizer"]["tokens"][0];
    assert_eq!(
        (token.get("payload"), token.get("termFrequency")),
        (None, None)
    );
}

/// The types of the tokens that a filter makes.
#[rstest]
#[case::fingerprint("whitespace", json!("fingerprint"), "b a", &["a b fingerprint"])]
#[case::parts("standard", json!("word_delimiter"), "a_b", &["a <ALPHANUM>", "b <ALPHANUM>"])]
#[case::synonyms(
    "whitespace", json!({"type": "synonym_graph", "synonyms": ["ab, x y"]}), "ab",
    &["x SYNONYM", "ab word", "y SYNONYM"]
)]
#[case::shingles("whitespace", json!("shingle"), "a b", &["a word", "a b shingle", "b word"])]
fn types_of_made_tokens(
    #[case] tokenizer: &str,
    #[case] filter: Value,
    #[case] text: &str,
    #[case] expected: &[&str],
) {
    let body = json!({"tokenizer": tokenizer, "filter": [filter], "text": text});
    let made = tokens(&body, false).into_iter();
    let made: Vec<String> = made
        .map(|(text, _, _, kind, _)| format!("{text} {kind}"))
        .collect();
    assert_eq!(made, expected);
}

/// Every stage that `explain` shows may have as many as the limit.
#[rstest]
#[case::as_many(false, 3, true)]
#[case::one_more(false, 2, false)]
#[case::as_many_after_a_filter(true, 3, true)]
#[case::one_more_after_a_filter(true, 2, false)]
fn no_more_tokens_than_the_limit(#[case] explain: bool, #[case] limit: usize, #[case] fits: bool) {
    // Two words, of which the filter makes three.
    let body = json!({
        "tokenizer": "whitespace", "filter": [{"type": "shingle"}], "text": "a b", "explain": explain,
    });
    let mut request = parse(body.to_string().as_bytes(), false).unwrap();
    request.max_tokens = limit;

    assert_eq!(analyze(&request, None).is_ok(), fits);
}
