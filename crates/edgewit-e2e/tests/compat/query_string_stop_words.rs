//! A clause that the analyzer leaves no words of, in `query_string` and `simple_query_string`, as OpenSearch 3.10.1 drops it.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/query-string/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const DOCUMENTS: [&str; 5] = ["the quick fox", "quick", "a fox and the dog", "the", "dog"];

/// The hits as `id:score`. `e` has the analyzer `english` and `s` `stop`; `t` keeps every word, and `k` is a keyword.
#[rstest]
#[case::required(json!({"query_string": {"query": "fox AND the", "fields": ["e"]}}), "0:0.277 2:0.277")]
#[case::first(json!({"query_string": {"query": "the AND fox", "fields": ["e"]}}), "0:0.277 2:0.277")]
#[case::plus(json!({"query_string": {"query": "+the fox", "fields": ["e"]}}), "0:0.277 2:0.277")]
#[case::all_words_required(json!({"query_string": {"query": "the^2 fox", "fields": ["e"], "default_operator": "and"}}), "0:0.277 2:0.277")]
#[case::phrase(json!({"query_string": {"query": "fox AND \"the a\"", "fields": ["e"]}}), "0:0.277 2:0.277")]
#[case::group(json!({"query_string": {"query": "fox AND (the OR a)", "fields": ["e"]}}), "0:0.277 2:0.277")]
#[case::field_of_a_group(json!({"query_string": {"query": "t:fox AND e:(the a)", "fields": ["e"]}}), "0:0.346 2:0.262")]
#[case::negated_group(json!({"query_string": {"query": "fox -(the a) dog -(the OR a)", "fields": ["e"], "default_operator": "and"}}), "2:0.555")]
#[case::left_in_a_group(json!({"query_string": {"query": "fox AND (the AND dog)", "fields": ["e"]}}), "2:0.555")]
#[case::alone(json!({"query_string": {"query": "the", "fields": ["e"]}}), "")]
#[case::negated_alone(json!({"query_string": {"query": "NOT the", "fields": ["e"]}}), "")]
#[case::only_a_negation_left(json!({"query_string": {"query": "+the -fox", "fields": ["e"]}}), "1:0.000 3:0.000 4:0.000")]
#[case::and_reaches_past_it(json!({"query_string": {"query": "\"dog\" \"the\" AND fox", "fields": ["e"]}}), "2:0.555")]
#[case::or_reaches_past_it(json!({"query_string": {"query": "\"dog\" \"the\" OR fox", "fields": ["e"], "default_operator": "and"}}), "2:0.555 4:0.365 0:0.277")]
#[case::one_field_keeps_it(json!({"query_string": {"query": "fox AND the", "fields": ["e", "t"]}}), "0:0.560 2:0.438")]
#[case::no_field_keeps_it(json!({"query_string": {"query": "dog AND the", "fields": ["e", "s"]}}), "4:0.365 2:0.277")]
#[case::keyword_keeps_it(json!({"query_string": {"query": "fox AND the", "fields": ["e", "k"]}}), "")]
#[case::counted_words(json!({"query_string": {"query": "quick the fox", "fields": ["e"], "minimum_should_match": "100%"}}), "0:0.555")]
#[case::named_analyzer(json!({"query_string": {"query": "fox AND the", "fields": ["t"], "analyzer": "stop"}}), "0:0.346 2:0.262")]
#[case::named_analyzer_on_a_keyword(json!({"query_string": {"query": "dog AND the", "fields": ["k"], "analyzer": "stop"}}), "4:1.000")]
#[case::quote_analyzer(json!({"query_string": {"query": "fox AND \"the\"", "fields": ["t"], "quote_analyzer": "stop"}}), "0:0.346 2:0.262")]
#[case::words_have_another_analyzer(json!({"query_string": {"query": "dog AND the", "fields": ["t"], "quote_analyzer": "stop"}}), "2:0.423")]
#[case::range(json!({"query_string": {"query": "fox AND e:>the", "fields": ["e"]}}), "")]
#[case::unmapped(json!({"query_string": {"query": "fox AND zz:the", "fields": ["e"]}}), "")]
#[case::simple_required(json!({"simple_query_string": {"query": "fox + the", "fields": ["e"]}}), "0:0.277 2:0.277")]
#[case::simple_first(json!({"simple_query_string": {"query": "the + fox", "fields": ["e"]}}), "0:0.277 2:0.277")]
#[case::simple_all_words(json!({"simple_query_string": {"query": "quick the fox", "fields": ["e"], "default_operator": "and"}}), "0:0.555")]
#[case::simple_negated(json!({"simple_query_string": {"query": "fox + -the", "fields": ["e"]}}), "0:0.277 2:0.277")]
#[case::simple_negated_alone(json!({"simple_query_string": {"query": "-the", "fields": ["e"]}}), "")]
#[case::simple_group(json!({"simple_query_string": {"query": "fox + (the | a)", "fields": ["e"]}}), "0:0.277 2:0.277")]
#[case::simple_operator_goes_on(json!({"simple_query_string": {"query": "dog the + fox", "fields": ["e"]}}), "2:0.555")]
#[case::simple_operator_waits(json!({"simple_query_string": {"query": "dog + the fox", "fields": ["e"]}}), "2:0.555")]
#[case::simple_star(json!({"simple_query_string": {"query": "*", "fields": ["e"]}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::simple_star_with_spaces(json!({"simple_query_string": {"query": " * ", "fields": ["zz"]}}), "0:1.000 1:1.000 2:1.000 3:1.000 4:1.000")]
#[case::simple_star_among_others(json!({"simple_query_string": {"query": "fox + *", "fields": ["e"]}}), "0:0.277 2:0.277")]
#[tokio::test]
async fn clauses_without_words_are_dropped(#[case] query: Value, #[case] expected: &str) {
    let index = unique_name("stop-words");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "e": {"type": "text", "analyzer": "english"},
        "s": {"type": "text", "analyzer": "stop"},
        "t": {"type": "text"},
        "k": {"type": "keyword"},
        "n": {"type": "integer"},
    }}});
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    for (n, document) in DOCUMENTS.iter().enumerate() {
        let source = json!({"e": document, "s": document, "t": document, "k": document, "n": n});
        let path = format!("/{index}/_doc/{n}?refresh=true");
        let (status, answer) = call("PUT", &path, Some(&source.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }

    let search = json!({"query": query, "sort": ["_score", {"n": "asc"}]}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&search)).await;
    delete_index_quietly(&index).await;

    let hits = answer["hits"]["hits"].as_array().unwrap().iter();
    let found: Vec<String> = hits
        .map(|hit| {
            format!(
                "{}:{:.3}",
                hit["_id"].as_str().unwrap(),
                hit["_score"].as_f64().unwrap()
            )
        })
        .collect();
    assert_eq!(found.join(" "), expected);
}
