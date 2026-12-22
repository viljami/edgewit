//! `highlight` on `keyword` fields: a value that the query matches is marked whole, and one it does not match is left
//! out.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/highlight/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// A fresh index of city names: `k` holds one or more as values, `t` as words, and `d` as words with a `keyword` in it.
async fn cities() -> String {
    let index = unique_name("highlight-keyword");
    let keyword = json!({"type": "keyword"});
    let body = json!({"mappings": {"properties": {
        "k": keyword,
        "t": {"type": "text"},
        "d": {"type": "text", "fields": {"raw": keyword}},
        "o": {"properties": {"k": keyword}},
        "short": {"type": "keyword", "ignore_above": 5},
        "off": {"type": "keyword", "index": false},
        "ip": {"type": "ip"},
    }}});
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let documents = [
        json!({"k": "new york", "t": "new york"}),
        json!({"k": "new", "t": "new"}),
        json!({"k": ["york", "new york", "New York"], "t": "york"}),
        json!({"d": "new york", "o": {"k": "new york"}}),
        json!({"k": 5, "short": ["york", "new york"], "off": "york", "ip": "10.0.0.1"}),
        json!({"k": "a <b> value longer than the size of one fragment"}),
    ];
    for (n, document) in documents.iter().enumerate() {
        let path = format!("/{index}/_doc/{}?refresh=true", n + 1);
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    index
}

/// The highlights of the hits of `query` that have any, by id.
async fn highlights(query: &Value, highlight: &Value) -> Value {
    let index = cities().await;
    let body = json!({"query": query, "highlight": highlight}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;
    let marked: Map<String, Value> = answer["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .filter_map(|hit| {
            let id = hit["_id"].as_str().expect("_id");
            Some((id.to_owned(), hit.get("highlight")?.clone()))
        })
        .collect();
    Value::Object(marked)
}

/// What marks `new york` in documents 1 and 3, and nothing else.
fn new_york() -> Value {
    json!({"1": {"k": ["<em>new york</em>"]}, "3": {"k": ["<em>new york</em>"]}})
}

#[rstest]
#[case::matches(json!({"match": {"k": "new york"}}))]
#[case::phrase(json!({"match_phrase": {"k": "new york"}}))]
#[case::nearly(json!({"match": {"k": {"query": "new yorx", "fuzziness": 1}}}))]
#[case::fuzzy(json!({"fuzzy": {"k": "new yorc"}}))]
#[case::last_word_started(json!({"match_bool_prefix": {"k": "new y"}}))]
#[case::prefix(json!({"prefix": {"k": "new y"}}))]
#[case::wildcard(json!({"wildcard": {"k": "new?*k"}}))]
#[case::regexp(json!({"regexp": {"k": "new.+"}}))]
#[case::range(json!({"range": {"k": {"gt": "new", "lte": "new z"}}}))]
#[case::filter(json!({"constant_score": {"filter": {"term": {"k": "new york"}}}}))]
#[case::words(json!({"query_string": {"query": "k:(new york)"}}))]
#[case::quoted(json!({"query_string": {"query": "k:\"new york\""}}))]
#[case::escaped(json!({"query_string": {"query": "k:new\\ york"}}))]
#[case::syntax_pattern(json!({"query_string": {"query": "k:new\\ *"}}))]
#[case::syntax_regex(json!({"query_string": {"query": "k:/new .*/"}}))]
#[case::syntax_range(json!({"query_string": {"query": "k:{new TO \"new z\"]"}}))]
#[case::simple(json!({"simple_query_string": {"query": "\"new york\"", "fields": ["k"]}}))]
#[tokio::test]
async fn a_matching_value_is_marked_whole(#[case] query: Value) {
    let marked = highlights(&query, &json!({"fields": {"*": {}}})).await;
    assert_eq!(marked, new_york());
}

#[rstest]
#[case::capitals_count(
    json!({"prefix": {"k": "New"}}),
    json!({"3": {"k": ["<em>New York</em>"]}})
)]
#[case::capitals_ignored(
    json!({"prefix": {"k": {"value": "NEW Y", "case_insensitive": true}}}),
    json!({"1": {"k": ["<em>new york</em>"]}, "3": {"k": ["<em>new york</em>", "<em>New York</em>"]}})
)]
#[case::beside_words(
    json!({"query_string": {"query": "new york", "fields": ["k", "t"]}}),
    json!({
        "1": {"k": ["<em>new york</em>"], "t": ["<em>new</em> <em>york</em>"]},
        "2": {"t": ["<em>new</em>"]},
        "3": {"k": ["<em>new york</em>"], "t": ["<em>york</em>"]},
    })
)]
#[case::each_word_alone(
    json!({"simple_query_string": {"query": "new york", "fields": ["k"]}}),
    json!({"2": {"k": ["<em>new</em>"]}, "3": {"k": ["<em>york</em>"]}})
)]
#[case::field_in_a_text(
    json!({"match": {"d.raw": "new york"}}),
    json!({"4": {"d.raw": ["<em>new york</em>"]}})
)]
#[case::field_in_an_object(
    json!({"match": {"o.k": "new york"}}),
    json!({"4": {"o.k": ["<em>new york</em>"]}})
)]
#[case::number(json!({"term": {"k": 5}}), json!({"5": {"k": ["<em>5</em>"]}}))]
#[case::value_past_ignore_above(
    json!({"bool": {"should": [{"terms": {"short": ["york", "new york"]}}]}}),
    json!({"5": {"short": ["<em>york</em>"]}})
)]
#[case::field_not_indexed(json!({"term": {"off": "york"}}), json!({}))]
#[case::address(json!({"term": {"ip": "10.0.0.1"}}), json!({}))]
#[tokio::test]
async fn only_what_the_query_matched_is_marked(#[case] query: Value, #[case] expected: Value) {
    let marked = highlights(&query, &json!({"fields": {"*": {}}})).await;
    assert_eq!(marked, expected);
}

#[rstest]
#[case::other_fields(
    json!({"match": {"t": "new"}}),
    json!({"require_field_match": false, "fields": {"*": {}}}),
    json!({"1": {"t": ["<em>new</em> york"]}, "2": {"k": ["<em>new</em>"], "t": ["<em>new</em>"]}})
)]
#[case::longer_than_a_fragment(
    json!({"prefix": {"k": "a "}}),
    json!({"encoder": "html", "fields": {"k": {"fragment_size": 10}}}),
    json!({"6": {"k": ["<em>a &lt;b&gt; value longer than the size of one fragment</em>"]}})
)]
#[case::one_fragment(
    json!({"terms": {"k": ["york", "New York"]}}),
    json!({"fields": {"k": {"number_of_fragments": 1}}}),
    json!({"3": {"k": ["<em>york</em>"]}})
)]
#[case::no_limit_on_fragments(
    json!({"terms": {"k": ["york", "New York"]}}),
    json!({"fields": {"k": {"number_of_fragments": 0}}}),
    json!({"3": {"k": ["<em>york</em>", "<em>New York</em>"]}})
)]
#[tokio::test]
async fn options_apply_to_whole_values(
    #[case] query: Value,
    #[case] highlight: Value,
    #[case] expected: Value,
) {
    assert_eq!(highlights(&query, &highlight).await, expected);
}
