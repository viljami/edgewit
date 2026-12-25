//! The token filter `concatenate_graph`: each way through a text as one token.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, unique_name},
};

const KIND: &str = "concatenate_graph";

/// The tokens that `filters` make of `text`, words between spaces.
async fn made(filters: &Value, text: &Value) -> Vec<String> {
    let body = json!({"tokenizer": "whitespace", "filter": filters, "text": text}).to_string();
    let answer = ok("POST", "/_analyze", Some(&body)).await;
    let tokens = answer["tokens"].as_array().unwrap().iter();
    tokens
        .map(|it| {
            let place = [&it["start_offset"], &it["end_offset"], &it["position"]];
            assert_eq!(
                (&it["type"], it.get("positionLength")),
                (&json!("word"), None)
            );
            format!(
                "{} {}-{} @{}",
                it["token"].as_str().unwrap(),
                place[0],
                place[1],
                place[2]
            )
        })
        .collect()
}

#[rstest]
#[case::words(json!([KIND]), json!(["a b ", "c", "d e"]), &["a b 0-4 @0", "c 5-6 @101", "d e 7-10 @202"])]
#[case::no_text(json!([KIND]), json!(""), &[])]
#[case::no_separator(json!([{"type": KIND, "token_separator": ""}]), json!("a b"), &["ab 0-3 @0"])]
#[case::separator_in_a_word(json!([{"type": KIND, "token_separator": "_"}]), json!("a_b c"), &["a__b_c 0-5 @0"])]
#[case::synonyms(
    json!([{"type": "synonym_graph", "synonyms": ["fast wifi, hotspot"]}, KIND]),
    json!("my fast wifi"),
    &["my fast wifi 0-12 @0", "my hotspot 0-12 @0"]
)]
#[case::a_longer_one_first(
    json!([{"type": "edge_ngram", "min_gram": 1, "max_gram": 2}, KIND]),
    json!("ab c"),
    &["a c 0-4 @0", "ab c 0-4 @0"]
)]
#[case::the_last_one(
    json!([{"type": "edge_ngram", "min_gram": 1, "max_gram": 2}, KIND]),
    json!("c ab"),
    &["c ab 0-4 @0", "c a 0-4 @0"]
)]
#[case::limited(
    json!([{"type": "synonym_graph", "synonyms": ["a, x", "b, y"]}, {"type": KIND, "max_graph_expansions": 3}]),
    json!("a b"),
    &["a b 0-3 @0", "a y 0-3 @0", "x b 0-3 @0"]
)]
#[case::gaps(
    json!(["stop", {"type": KIND, "preserve_position_increments": true}]),
    json!("the cat and the dog the"),
    &[" cat   dog  0-23 @0"]
)]
#[case::no_gaps(json!(["stop", KIND]), json!("the cat and the dog the"), &["cat dog 0-23 @0"])]
#[case::filters_after(json!([KIND, "uppercase", {"type": "truncate", "length": 3}]), json!("ab cd"), &["AB  0-5 @0"])]
#[tokio::test]
async fn ways_through_a_text(
    #[case] filters: Value,
    #[case] text: Value,
    #[case] expected: &[&str],
) {
    assert_eq!(made(&filters, &text).await, expected);
}

/// The token is new: it has no payload, no mark for stemmers, and counts once.
#[tokio::test]
async fn attributes_of_the_token() {
    let body = json!({
        "tokenizer": {"type": "char_group", "tokenize_on_chars": ["whitespace"]},
        "filter": ["delimited_payload", "delimited_term_freq", "porter_stem", KIND],
        "text": "dogs|1 b", "explain": true,
    });
    let answer = ok("POST", "/_analyze", Some(&body.to_string())).await;
    let expected = json!([{
        "token": "dog b", "bytes": "[64 6f 67 20 62]", "type": "word", "start_offset": 0, "end_offset": 8,
        "position": 0, "positionLength": 1, "termFrequency": 1,
    }]);
    assert_eq!(answer["detail"]["tokenfilters"][3]["tokens"], expected);
}

/// An index of names, where `mr` can stand for `mister`, with a `limit` of ways.
async fn index(limit: i32) -> String {
    let index = unique_name("concatenate-graph");
    let whole = json!({"type": "text", "analyzer": "whole"});
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0, "analysis": {
            "filter": {
                "titles": {"type": "synonym_graph", "synonyms": ["mr, mister", "mr t, tureaud"]},
                "whole": {"type": KIND, "max_graph_expansions": limit},
            },
            "analyzer": {"whole": {"tokenizer": "whitespace", "filter": ["titles", "whole"]}},
        }},
        "mappings": {"properties": {
            "name": whole, "typed": {"type": "completion", "analyzer": "whole"},
        }},
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    index
}

/// A name is found by each way to write it, whole.
#[rstest]
#[case::as_written(json!({"match": {"name": "mr t"}}), &["1"])]
#[case::another_way(json!({"match": {"name": "tureaud"}}), &["1"])]
#[case::a_part(json!({"term": {"name": "mister"}}), &[])]
#[case::a_start(json!({"prefix": {"name": "mister b"}}), &["2"])]
#[case::phrase(json!({"match_phrase": {"name": "mr bean"}}), &["2"])]
#[tokio::test]
async fn searches(#[case] query: Value, #[case] expected: &[&str]) {
    let index = index(100).await;
    for (id, name) in [(1, "mister t"), (2, "mr bean")] {
        let document = json!({"name": name, "typed": name}).to_string();
        let path = format!("/{index}/_doc/{id}?refresh=true");
        assert!(call("PUT", &path, Some(&document)).await.0.is_success());
    }
    let ids = |hits: &Value| {
        let hits = hits.as_array().unwrap().iter();
        hits.map(|hit| hit["_id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let path = format!("/{index}/_search");
    let body = json!({
        "query": query,
        "suggest": {"s": {"prefix": "mister b", "completion": {"field": "typed"}}},
    });
    let answer = ok("POST", &path, Some(&body.to_string())).await;
    assert_eq!(ids(&answer["hits"]["hits"]), expected);
    assert_eq!(ids(&answer["suggest"]["s"][0]["options"]), ["2"]);
    delete_index_quietly(&index).await;
}

/// With a limit of 1, finding the ways may cost 10 steps.
#[tokio::test]
async fn a_text_with_too_many_ways() {
    let index = index(1).await;
    let text = "mr bean and mr t";
    let kind = "too_complex_to_determinize_exception";
    let reason = "Determinizing automaton with 28 states and 29 transitions would require more than 1 effort.";
    for field in ["name", "typed"] {
        let document = json!({field: text}).to_string();
        let answer = refused("PUT", &format!("/{index}/_doc/1"), Some(&document)).await;
        assert_eq!(answer, (500, kind.to_owned(), reason.to_owned()), "{field}");
    }
    let body = json!({"query": {"match": {"name": text}}}).to_string();
    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
    assert_eq!(status, 400, "{answer}");
    let error = &answer["error"]["failed_shards"][0]["reason"];
    assert_eq!(error["reason"], format!("failed to create query: {reason}"));
    assert_eq!(error["caused_by"], json!({"type": kind, "reason": reason}));
    delete_index_quietly(&index).await;
}

/// A separator is refused with the definition, a limit once an analyzer has the filter.
#[rstest]
#[case::separator(json!({"token_separator": "ab"}), false, "token_separator must be either empty or a single character")]
#[case::limit(json!({"max_graph_expansions": 0}), true, "Failed to build analyzers: [a]")]
#[tokio::test]
async fn settings_that_are_refused(
    #[case] settings: Value,
    #[case] accepted_unused: bool,
    #[case] reason: &str,
) {
    let index = unique_name("concatenate-graph");
    let path = format!("/{index}");
    let mut filter = settings;
    filter["type"] = json!(KIND);
    let mut body = json!({"settings": {"analysis": {"filter": {"f": filter}}}});
    let (status, _) = call("PUT", &path, Some(&body.to_string())).await;
    assert_eq!(status.is_success(), accepted_unused);
    delete_index_quietly(&index).await;

    body["settings"]["analysis"]["analyzer"] =
        json!({"a": {"tokenizer": "whitespace", "filter": "f"}});
    let expected = (
        400,
        "illegal_argument_exception".to_owned(),
        reason.to_owned(),
    );
    assert_eq!(
        refused("PUT", &path, Some(&body.to_string())).await,
        expected
    );
    delete_index_quietly(&index).await;
}
