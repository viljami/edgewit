//! Normalizers in `index.analysis.normalizer` and the `keyword` fields that use them, as OpenSearch 3.10.1 answers them:
//! what may be defined, what a mapping and its updates may say, and `_analyze`.
//! <https://docs.opensearch.org/3.10/analyzers/normalizers/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{call::call, index::unique_name, transcript::Transcript};

/// `n` spells out `&` and drops case and accents; `up` writes capitals; `n` in `lc` is OpenSearch's own.
fn analysis() -> Value {
    json!({
        "char_filter": {
            "and": {"type": "mapping", "mappings": ["&=>and"]},
            "tags": {"type": "html_strip"},
        },
        "filter": {
            "few": {"type": "stop"},
            "start": {"type": "truncate", "length": 2},
            "dashes": {"type": "pattern_replace", "pattern": "-", "replacement": ""},
        },
        "normalizer": {
            "n": {"type": "custom", "char_filter": ["and"], "filter": ["lowercase", "asciifolding"]},
            "up": {"filter": "uppercase"},
            "start": {"filter": ["start", "trim"]},
            "lc": {"type": "lowercase"},
        },
    })
}

/// The error of `method path` with `body`: `type: reason`.
async fn refused(method: &str, path: &str, body: &Value) -> String {
    let (status, answer) = call(method, path, Some(&body.to_string())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let text = |key: &str| answer["error"][key].as_str().unwrap().to_owned();
    format!("{}: {}", text("type"), text("reason"))
}

#[rstest]
#[case::tokenizer(json!({"type": "custom", "tokenizer": "keyword", "filter": ["few"]}), "Custom normalizer [my] cannot configure a tokenizer")]
#[case::unknown_type(json!({"type": "standard"}), "Unknown normalizer type [standard] for [my]")]
#[case::unknown_filter(json!({"filter": ["zz"]}), "Custom Analyzer [my] failed to find filter under name [zz]")]
#[case::unknown_char_filter(json!({"char_filter": ["zz"]}), "Custom normalizer [my] failed to find char_filter under name [zz]")]
#[case::filter_that_drops_words(json!({"filter": ["lowercase", "few"]}), "Custom normalizer [my] may not use filter [few]")]
#[case::filter_that_replaces(json!({"filter": ["dashes"]}), "Custom normalizer [my] may not use filter [dashes]")]
#[case::filter_that_stems(json!({"filter": ["porter_stem"]}), "Custom normalizer [my] may not use filter [porter_stem]")]
#[case::filter_that_splits(json!({"filter": ["word_delimiter"]}), "Custom normalizer [my] may not use filter [word_delimiter]")]
#[case::char_filter_of_the_index(json!({"char_filter": ["tags"]}), "Custom normalizer [my] may not use char filter [tags]")]
#[case::char_filter_of_opensearch(json!({"char_filter": ["html_strip"]}), "Custom normalizer [my] may not use char filter [html_strip]")]
#[tokio::test]
async fn definitions_that_are_refused(#[case] normalizer: Value, #[case] reason: &str) {
    let mut analysis = analysis();
    analysis["normalizer"]["my"] = normalizer;
    // An analyzer that fails too is not mentioned.
    analysis["analyzer"] = json!({"broken": {"tokenizer": "zz"}});
    let path = format!("/{}", unique_name("normalizer-refused"));

    let error = refused("PUT", &path, &json!({"settings": {"analysis": analysis}})).await;

    assert_eq!(error, format!("illegal_argument_exception: {reason}"));
}

#[rstest]
#[case::unknown(json!({"type": "keyword", "normalizer": "zz"}), "normalizer [zz] not found for field [f]")]
#[case::number(json!({"type": "keyword", "normalizer": 3}), "normalizer [3] not found for field [f]")]
#[case::null(json!({"type": "keyword", "normalizer": null}), "[normalizer] on mapper [f] of type [keyword] must not have a [null] value")]
#[case::on_text(json!({"type": "text", "normalizer": "n"}), "unknown parameter [normalizer] on mapper [f] of type [text]")]
#[case::in_a_subfield(json!({"type": "text", "fields": {"raw": {"type": "keyword", "normalizer": "zz"}}}), "normalizer [zz] not found for field [raw]")]
#[case::in_an_object(json!({"properties": {"a": {"type": "keyword", "normalizer": "zz"}}}), "normalizer [zz] not found for field [a]")]
#[case::split_is_no_flag(json!({"type": "keyword", "split_queries_on_whitespace": "yes"}), "Failed to parse value [yes] as only [true] or [false] are allowed.")]
#[case::split_is_null(json!({"type": "keyword", "split_queries_on_whitespace": null}), "[split_queries_on_whitespace] on mapper [f] of type [keyword] must not have a [null] value")]
#[case::split_on_text(json!({"type": "text", "split_queries_on_whitespace": true}), "unknown parameter [split_queries_on_whitespace] on mapper [f] of type [text]")]
#[tokio::test]
async fn mappings_that_are_refused(#[case] field: Value, #[case] reason: &str) {
    let path = format!("/{}", unique_name("normalizer-mapping"));
    let body = json!({
        "settings": {"analysis": analysis()},
        "mappings": {"properties": {"f": field}},
    });

    let error = refused("PUT", &path, &body).await;

    assert_eq!(
        error,
        format!("mapper_parsing_exception: Failed to parse mapping [_doc]: {reason}")
    );
}

/// A normalizer stays as it was made; whether queries are split may change.
#[tokio::test]
async fn a_mapping_is_updated() {
    let body = json!({
        "settings": {"analysis": analysis()},
        "mappings": {
            "properties": {
                "f": {"type": "keyword", "normalizer": "n", "split_queries_on_whitespace": "true"},
                "g": {"type": "keyword", "normalizer": "default", "split_queries_on_whitespace": false},
                "b": {"type": "keyword", "normalizer": "lowercase"},
            },
            "dynamic_templates": [
                {"good": {"match": "good*", "mapping": {"type": "keyword", "normalizer": "up"}}},
                {"bad": {"match": "bad*", "mapping": {"type": "keyword", "normalizer": "zz"}}},
            ],
        },
    });
    let mut t = Transcript::create("normalizer-update", &body).await;
    let updates = [
        json!({"f": {"type": "keyword"}}),
        json!({"f": {"type": "keyword", "normalizer": "up"}}),
        json!({"g": {"type": "keyword", "normalizer": "up", "index": false, "doc_values": false}}),
        json!({"g": {"type": "keyword", "normalizer": "zz"}}),
        json!({"h": {"type": "keyword", "normalizer": "zz"}, "i": {"type": "keyword"}}),
        json!({"f": {"type": "keyword", "normalizer": "n"}}),
        json!({"h": {"type": "keyword", "normalizer": "up", "split_queries_on_whitespace": true}}),
    ];
    let mut answers = Vec::new();
    for update in updates {
        let body = json!({"properties": update}).to_string();
        let answer = t.send("PUT", "/{index}/_mapping", Some(&body)).await;
        let mapping = t.send("GET", "/{index}/_mapping", None).await;
        let error = answer["error"]["reason"].clone();
        answers.push(
            json!({"update": update, "error": error, "then": mapping["{index}"]["mappings"]["properties"]}),
        );
    }
    for document in [json!({"good1": "a"}), json!({"bad1": "a"})] {
        let body = document.to_string();
        let answer = t.send("PUT", "/{index}/_doc/1", Some(&body)).await;
        answers.push(json!({"document": document, "error": answer["error"]["reason"]}));
    }
    answers.push(t.send("GET", "/{index}/_mapping", None).await);
    t.finish().await;

    assert_json_snapshot!(answers);
}

#[tokio::test]
async fn analyze_shows_what_a_normalizer_makes() {
    let body = json!({
        "settings": {"analysis": analysis()},
        "mappings": {"properties": {
            "f": {"type": "keyword", "normalizer": "n", "split_queries_on_whitespace": true},
            "g": {"type": "keyword"},
        }},
    });
    let mut t = Transcript::create("normalizer-analyze", &body).await;
    let requests = [
        json!({"normalizer": "n", "text": "A&É b"}),
        json!({"normalizer": "n", "text": ["A B", "C"]}),
        json!({"normalizer": "n", "text": ""}),
        json!({"normalizer": "start", "text": " Ab"}),
        json!({"normalizer": "lc", "text": "ÅB C"}),
        json!({"normalizer": "lowercase", "text": "ÅB C"}),
        json!({"normalizer": "n", "field": "g", "text": "AB"}),
        json!({"field": "f", "text": "A&É b"}),
        json!({"field": "g", "text": "A&É b"}),
        json!({"field": "f", "text": "A&É b", "explain": true}),
        json!({"normalizer": "zz", "text": "a"}),
        json!({"normalizer": "n", "filter": ["uppercase"], "text": "a"}),
    ];
    let mut answers = Vec::new();
    for request in requests {
        let body = request.to_string();
        let answer = t.send("POST", "/{index}/_analyze", Some(&body)).await;
        let answer = answer["error"].get("reason").unwrap_or(&answer);
        answers.push(json!([request, answer]));
    }
    t.finish().await;

    assert_json_snapshot!(answers);
}
