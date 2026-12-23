//! The `query_string` query and the `q` URL parameter of `_search` and `_count`, as OpenSearch 3.10.1 answers
//! them. Only matching ids and counts are compared: scores of the Lucene syntax are not part of the contract.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/query-string/>

use std::fmt::Write;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const DOCUMENTS: [&str; 4] = [
    r#"{"title":"quick brown fox","body":"the lazy dog","k":"a","n":1}"#,
    r#"{"title":"lazy dogs","body":"dogs sleep all day","k":"b","n":2}"#,
    r#"{"title":"brown bread","body":"bread with butter","n":3}"#,
    r#"{"title":"foxes","body":"a fox and a quick dog","k":"c","n":10}"#,
];

/// A fresh one-shard index holding [`DOCUMENTS`] with ids `1` to `4`.
async fn index_with_text(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "title": {"type": "text"}, "body": {"type": "text"}, "k": {"type": "keyword"}, "n": {"type": "long"},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut bulk = String::new();
    for (n, doc) in DOCUMENTS.iter().enumerate() {
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{}\"}}}}\n{doc}", n + 1).unwrap();
    }
    let (status, answer) = call("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    name
}

/// A fresh index of city names: `k` holds one as a value, `t` and `u` as words.
async fn index_with_cities() -> String {
    let index = unique_name("qs-cities");
    let body = json!({"mappings": {"properties": {
        "k": {"type": "keyword"}, "t": {"type": "text"}, "u": {"type": "text"}, "n": {"type": "long"},
    }}});
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let documents = [
        json!({"k": "new york", "t": "new york"}),
        json!({"k": "new", "t": "new", "u": "york"}),
        json!({"k": "york", "t": "york", "n": 5}),
        json!({"t": "new york city", "n": 6}),
    ];
    for (n, document) in documents.iter().enumerate() {
        let path = format!("/{index}/_doc/{}?refresh=true", n + 1);
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    index
}

/// The ids of the hits, sorted.
fn hit_ids(answer: &Value) -> Vec<String> {
    let mut ids: Vec<String> = answer["hits"]["hits"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

#[rstest]
#[case::one_field(json!({"query": "fox", "default_field": "title"}), &["1"])]
#[case::every_field(json!({"query": "fox"}), &["1", "4"])]
#[case::listed_fields(json!({"query": "butter OR sleep", "fields": ["title", "body"]}), &["2", "3"])]
#[case::field_and_operator(json!({"query": "title:brown AND body:bread"}), &["3"])]
#[case::grouped_field(json!({"query": "title:(quick OR lazy)"}), &["1", "2"])]
#[case::excluded_term(json!({"query": "brown -bread", "default_field": "title"}), &["1"])]
#[case::default_and(json!({"query": "lazy dog", "default_field": "body", "default_operator": "AND"}), &["1"])]
#[case::keyword(json!({"query": "k:a"}), &["1"])]
#[case::inclusive_range(json!({"query": "n:[2 TO 3]"}), &["2", "3"])]
#[case::open_range(json!({"query": "n:>=3"}), &["3", "4"])]
#[case::phrase(json!({"query": "body:\"quick dog\""}), &["4"])]
#[case::prefix(json!({"query": "title:fox*"}), &["1", "4"])]
#[case::exists(json!({"query": "_exists_:k"}), &["1", "2", "4"])]
#[case::missing(json!({"query": "NOT _exists_:k"}), &["3"])]
#[case::everything(json!({"query": "*"}), &["1", "2", "3", "4"])]
#[case::nothing(json!({"query": ""}), &[])]
#[case::spaces(json!({"query": "  "}), &[])]
#[case::phrase_type(json!({"query": "quick fox", "default_field": "title", "type": "phrase"}), &[])]
#[case::phrase_type_with_slop(
    json!({"query": "quick fox", "default_field": "title", "type": "phrase", "phrase_slop": 1}),
    &["1"]
)]
#[case::phrase_type_between_operators(
    json!({"query": "quick AND fox", "default_field": "title", "type": "phrase"}),
    &["1"]
)]
#[tokio::test]
async fn query_string_matches_lucene_syntax(#[case] options: Value, #[case] expected: &[&str]) {
    let index = index_with_text("qs").await;
    let body = json!({"query": {"query_string": options}}).to_string();

    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;

    delete_index_quietly(&index).await;
    assert_eq!(hit_ids(&answer), expected, "{answer}");
}

#[tokio::test]
async fn q_parameter_replaces_the_body_query() {
    let index = index_with_text("qs-url").await;

    let by_field = ok("GET", &format!("/{index}/_search?q=title:fox"), None).await;
    let with_df = ok("GET", &format!("/{index}/_search?q=brown&df=title"), None).await;
    let with_and = ok(
        "GET",
        &format!("/{index}/_search?q=lazy%20dog&df=body&default_operator=AND"),
        None,
    )
    .await;
    let over_body = ok(
        "POST",
        &format!("/{index}/_search?q=k:b"),
        Some(r#"{"query":{"match_all":{}},"size":5}"#),
    )
    .await;
    let count = ok("GET", &format!("/{index}/_count?q=n:%3E1"), None).await;

    delete_index_quietly(&index).await;
    assert_eq!(hit_ids(&by_field), ["1"], "{by_field}");
    assert_eq!(hit_ids(&with_df), ["1", "3"], "{with_df}");
    assert_eq!(hit_ids(&with_and), ["1"], "{with_and}");
    assert_eq!(hit_ids(&over_body), ["2"], "{over_body}");
    assert_eq!(count["count"], 3, "{count}");
}

#[rstest]
#[case::unclosed_group("title:(fox")]
#[case::unclosed_phrase("\"quick fox")]
#[case::empty_group("fox ()")]
#[case::leading_wildcard_off("*ox")]
#[tokio::test]
async fn query_string_refuses_malformed_syntax(#[case] text: &str) {
    let index = index_with_text("qs-bad").await;
    let mut options = json!({"query": text, "default_field": "title"});
    if text.starts_with('*') {
        options["allow_leading_wildcard"] = json!(false);
    }
    let body = json!({"query": {"query_string": options}}).to_string();

    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;

    delete_index_quietly(&index).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
}

/// A group that needs all of its clauses around one that needs any, and so on: each level is work once, not twice.
#[tokio::test]
async fn deep_groups_of_and_and_or_are_answered() {
    let index = index_with_text("qs-deep").await;
    let query = (0..60).fold("fox".to_owned(), |inner, level| {
        if level % 2 == 0 {
            format!("(nothing OR {inner})")
        } else {
            format!("(quick AND {inner})")
        }
    });
    let body = json!({"query": {"query_string": {"query": query, "fields": ["title", "body"]}}});
    let answer = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(&body.to_string()),
    )
    .await;
    assert_eq!(hit_ids(&answer), ["1", "4"]);
    delete_index_quietly(&index).await;
}

/// Groups nest at most 200 deep in `query_string` (`search.query.max_query_nesting_depth`) and 1000 deep in
/// `simple_query_string`; a deeper text fails the search instead of overflowing the parser's stack.
#[rstest]
#[case::query_string_at_the_limit("query_string", 200, None)]
#[case::query_string_past_the_limit("query_string", 201, Some("Failed to parse query ["))]
#[case::simple_at_the_limit("simple_query_string", 1000, None)]
#[case::simple_past_the_limit(
    "simple_query_string",
    1001,
    Some(
        "failed to create query: [simple_query_string] query text nests parentheses deeper than the limit of [1000]"
    )
)]
#[tokio::test]
async fn query_strings_limit_how_deep_groups_nest(
    #[case] kind: &str,
    #[case] depth: usize,
    #[case] refused: Option<&str>,
) {
    let name = index_with_text("qs-depth").await;
    let text = format!("{}fox{}", "(".repeat(depth), ")".repeat(depth));
    let body = json!({"query": {kind: {"query": text, "fields": ["title"]}}});
    let (status, answer) = call("POST", &format!("/{name}/_search"), Some(&body.to_string())).await;
    delete_index_quietly(&name).await;
    match refused {
        None => assert_eq!(hit_ids(&answer), ["1"], "{status}"),
        Some(reason) => {
            assert_eq!(status, StatusCode::BAD_REQUEST);
            let cause = &answer["error"]["root_cause"][0];
            assert_eq!(cause["type"], "query_shard_exception");
            assert!(
                cause["reason"].as_str().unwrap().starts_with(reason),
                "{cause}"
            );
        }
    }
}

/// With every field as the default, a field that cannot hold the text matches nothing (`Some(ids)`); with
/// `lenient: false`, or with fields listed, the search fails (`None`).
#[rstest]
#[case::word_on_a_number(json!({"query": "n:abc"}), Some(&[][..]))]
#[case::pattern_on_a_number(json!({"query": "n:ab*"}), Some(&[][..]))]
#[case::range_on_a_number(json!({"query": "n:[a TO b]"}), Some(&[][..]))]
#[case::bad_regex(json!({"query": "title:/[a/"}), Some(&[][..]))]
#[case::other_clauses_still_match(json!({"query": "n:abc OR title:bread"}), Some(&["3"][..]))]
#[case::star_among_the_fields(json!({"query": "n:abc", "fields": ["title", "*"]}), Some(&[][..]))]
#[case::pattern_over_every_field(json!({"query": "butt*"}), Some(&["3"][..]))]
#[case::strict_word(json!({"query": "n:abc", "lenient": false}), None)]
#[case::strict_pattern(json!({"query": "n:ab*", "lenient": false}), None)]
#[case::strict_range(json!({"query": "n:[a TO b]", "lenient": false}), None)]
#[case::strict_pattern_over_every_field(json!({"query": "butt*", "lenient": false}), None)]
#[case::listed_fields_are_strict(json!({"query": "n:abc", "fields": ["title"]}), None)]
#[case::lenient_listed_fields(json!({"query": "butt*", "fields": ["body", "n"], "lenient": true}), Some(&["3"][..]))]
#[tokio::test]
async fn query_string_is_lenient_over_every_field(
    #[case] options: Value,
    #[case] expected: Option<&[&str]>,
) {
    let index = index_with_text("qs-lenient").await;
    let body = json!({"query": {"query_string": options}}).to_string();

    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;

    delete_index_quietly(&index).await;
    match expected {
        Some(expected) => {
            assert_eq!(status, StatusCode::OK, "{answer}");
            assert_eq!(hit_ids(&answer), expected, "{answer}");
        }
        None => assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}"),
    }
}

/// Over several fields a pattern, a range or a word scores its best field, plus `tie_breaker` times the others;
/// `simple_query_string` sums the fields. Keyword, pattern and range matches each score a constant 1.
#[rstest]
#[case::wildcard("query_string", json!({"query": "wol*"}), 1.0)]
#[case::regex("query_string", json!({"query": "/wol.*/"}), 1.0)]
#[case::tie_breaker("query_string", json!({"query": "wol*", "fields": ["t", "k"], "tie_breaker": 0.5}), 1.5)]
#[case::most_fields_prefix(
    "query_string",
    json!({"query": "wol*", "fields": ["t", "k"], "type": "most_fields"}),
    2.0
)]
#[case::most_fields_word(
    "query_string",
    json!({"query": "wolf", "fields": ["k", "k2"], "type": "most_fields"}),
    2.0
)]
#[case::field_boosts("query_string", json!({"query": "wol*", "fields": ["t^3", "k"]}), 3.0)]
#[case::range("query_string", json!({"query": "[7 TO 7]", "fields": ["n^2", "m"]}), 2.0)]
#[case::word("query_string", json!({"query": "wolf", "fields": ["k", "k2"]}), 1.0)]
#[case::simple_prefix("simple_query_string", json!({"query": "wol*", "fields": ["t", "k"]}), 2.0)]
#[case::simple_word("simple_query_string", json!({"query": "wolf", "fields": ["k", "k2"]}), 2.0)]
#[tokio::test]
async fn query_strings_combine_the_scores_of_several_fields(
    #[case] kind: &str,
    #[case] options: Value,
    #[case] expected: f64,
) {
    let index = unique_name("qs-best");
    let body = json!({"mappings": {"properties": {
        "t": {"type": "text"}, "k": {"type": "keyword"}, "k2": {"type": "keyword"},
        "n": {"type": "long"}, "m": {"type": "long"},
    }}});
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    let document = json!({"t": "wolf", "k": "wolf", "k2": "wolf", "n": 7, "m": 7}).to_string();
    let path = format!("/{index}/_doc/1?refresh=true");
    let (status, answer) = call("PUT", &path, Some(&document)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let body = json!({"query": {kind: options}}).to_string();

    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;

    delete_index_quietly(&index).await;
    let score = answer["hits"]["max_score"].as_f64();
    assert!(
        score.is_some_and(|score| (score - expected).abs() < 1e-6),
        "{answer}"
    );
}

/// Neighbouring words without an operator, a modifier or a field between them are one text for each field: a `keyword`
/// holds them as one value, and a document matches all of them (`AND`) in one field or not at all.
#[rstest]
#[case::keyword(json!({"query": "k:(new york)"}), &["1"])]
#[case::spaces_between_are_one(json!({"query": "k:(new    york)"}), &["1"])]
#[case::default_keyword(json!({"query": "new york", "default_field": "k"}), &["1"])]
#[case::every_field(json!({"query": "new york", "default_operator": "AND"}), &["1", "4"])]
#[case::all_in_one_of_two_texts(
    json!({"query": "new york", "fields": ["t", "u"], "default_operator": "AND"}),
    &["1", "4"]
)]
#[case::keyword_and_text(json!({"query": "+new york", "fields": ["k", "t"]}), &["1", "2", "4"])]
#[case::operator_between(json!({"query": "k:(new OR york)"}), &["2", "3"])]
#[case::operator_after(json!({"query": "k:(new york OR paris)"}), &["2", "3"])]
#[case::excluded_after(json!({"query": "k:(new york -paris)"}), &["1"])]
#[case::boosted_word(json!({"query": "k:(new york^2)"}), &["2", "3"])]
#[case::fuzzy_word(json!({"query": "k:(new york~)"}), &["2", "3"])]
#[case::pattern_between(json!({"query": "k:(new yor* york)"}), &["2", "3"])]
#[case::field_between(json!({"query": "k:new k:york"}), &["2", "3"])]
#[case::phrase_up_to_the_last_word(json!({"query": "new yor", "fields": ["t", "u"], "type": "phrase_prefix"}), &["1", "4"])]
#[case::operator_ends_a_phrase(json!({"query": "new AND yor", "fields": ["t", "u"], "type": "phrase_prefix"}), &["1", "2", "4"])]
#[case::quoted_words_are_whole(json!({"query": "\"new yor\"", "fields": ["t"], "type": "phrase_prefix"}), &[])]
#[case::last_word_starts_one(json!({"query": "paris yor", "fields": ["t", "u"], "type": "bool_prefix"}), &["1", "2", "3", "4"])]
#[case::each_word_in_any_field(json!({"query": "paris york", "fields": ["t", "u"], "type": "cross_fields"}), &["1", "2", "3", "4"])]
#[case::every_word_in_any_field(
    json!({"query": "new york city", "fields": ["t", "u"], "type": "cross_fields", "default_operator": "AND"}),
    &["4"]
)]
#[case::minimum_of_words_in_any_field(
    json!({"query": "new york city", "fields": ["t", "u"], "type": "cross_fields", "minimum_should_match": 2}),
    &["1", "2", "4"]
)]
#[case::minimum_with_a_started_word(
    json!({"query": "new yor", "default_field": "t", "type": "bool_prefix", "minimum_should_match": 2}),
    &["1", "4"]
)]
#[case::minimum_in_one_text(
    json!({"query": "new york city", "default_field": "t", "minimum_should_match": "3"}),
    &["4"]
)]
#[case::minimum_over_one_clause(
    json!({"query": "new york city", "fields": ["t", "u"], "minimum_should_match": "3"}),
    &["1", "2", "3", "4"]
)]
#[case::number_beside_text(json!({"query": "new 5", "fields": ["t", "n"], "lenient": true}), &["1", "2", "4"])]
#[tokio::test]
async fn neighbouring_words_are_one_text_for_each_field(
    #[case] options: Value,
    #[case] expected: &[&str],
) {
    let index = index_with_cities().await;
    let body = json!({"query": {"query_string": options}}).to_string();

    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;

    delete_index_quietly(&index).await;
    assert_eq!(hit_ids(&answer), expected, "{answer}");
}

#[tokio::test]
async fn neighbouring_words_on_a_number_fail_as_one_text() {
    let index = index_with_cities().await;
    let body = json!({"query": {"query_string": {"query": "5 6", "fields": ["n"]}}}).to_string();

    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;

    delete_index_quietly(&index).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let cause = &answer["error"]["root_cause"][0];
    assert_eq!(cause["type"], "query_shard_exception", "{answer}");
    assert_eq!(
        cause["reason"], "failed to create query: For input string: \"5 6\"",
        "{answer}"
    );
}

#[tokio::test]
async fn query_string_refuses_an_unknown_type() {
    let index = index_with_text("qs-type").await;
    let body = json!({"query": {"query_string": {"query": "fox", "type": "bogus"}}}).to_string();

    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;

    delete_index_quietly(&index).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let cause = &answer["error"]["root_cause"][0];
    assert_eq!(cause["type"], "parse_exception", "{answer}");
    assert_eq!(
        cause["reason"],
        "failed to parse [multi_match] query type [bogus]. unknown type."
    );
}
