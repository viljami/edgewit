//! `_analyze`, as OpenSearch 3.10.1 answers it: built-in analyzers, a tokenizer with filters, a field's analyzer,
//! `explain`, and the errors.
//! <https://docs.opensearch.org/3.10/api-reference/analyze-apis/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

fn token(text: &str, start: u64, end: u64, kind: &str, position: u64) -> Value {
    json!({"token": text, "start_offset": start, "end_offset": end, "type": kind, "position": position})
}

async fn analyze(path: &str, body: &Value) -> Value {
    ok("POST", path, Some(&body.to_string())).await
}

#[tokio::test]
async fn built_in_analyzers_answer_offsets_types_and_positions() {
    let standard = analyze(
        "/_analyze",
        &json!({"analyzer": "standard", "text": ["Hello World-2 the 1.5 ☺ 中文", "Second"]}),
    )
    .await;
    let stop = analyze(
        "/_analyze",
        &json!({"analyzer": "stop", "text": "the quick fox"}),
    )
    .await;
    let default = analyze("/_analyze", &json!({"text": "Ab1 c"})).await;

    assert_eq!(
        standard["tokens"],
        json!([
            token("hello", 0, 5, "<ALPHANUM>", 0),
            token("world", 6, 11, "<ALPHANUM>", 1),
            token("2", 12, 13, "<NUM>", 2),
            token("the", 14, 17, "<ALPHANUM>", 3),
            token("1.5", 18, 21, "<NUM>", 4),
            token("☺", 22, 23, "<EMOJI>", 5),
            token("中", 24, 25, "<IDEOGRAPHIC>", 6),
            token("文", 25, 26, "<IDEOGRAPHIC>", 7),
            token("second", 27, 33, "<ALPHANUM>", 8),
        ])
    );
    assert_eq!(
        stop["tokens"],
        json!([
            token("quick", 4, 9, "word", 1),
            token("fox", 10, 13, "word", 2)
        ])
    );
    assert_eq!(
        default["tokens"],
        json!([
            token("ab1", 0, 3, "<ALPHANUM>", 0),
            token("c", 4, 5, "<ALPHANUM>", 1)
        ])
    );
}

#[tokio::test]
async fn a_tokenizer_with_filters_builds_an_analyzer() {
    let custom = analyze(
        "/_analyze",
        &json!({"tokenizer": "whitespace", "filter": ["uppercase", {"type": "stop", "stopwords": ["B"]}],
                "text": ["a B c", "d"]}),
    )
    .await;
    let normalizer = analyze(
        "/_analyze",
        &json!({"filter": ["lowercase"], "text": "A B"}),
    )
    .await;
    let explained = analyze(
        "/_analyze",
        &json!({"tokenizer": {"type": "letter"}, "filter": ["lowercase"], "explain": true, "text": "Ab1"}),
    )
    .await;

    assert_eq!(
        custom["tokens"],
        json!([
            token("A", 0, 1, "word", 0),
            token("C", 4, 5, "word", 2),
            token("D", 6, 7, "word", 103),
        ])
    );
    assert_eq!(normalizer["tokens"], json!([token("a b", 0, 3, "word", 0)]));
    let with = |text: &str, bytes: &str| {
        let mut token = token(text, 0, 2, "word", 0);
        token["bytes"] = bytes.into();
        token["positionLength"] = 1.into();
        token["termFrequency"] = 1.into();
        token
    };
    assert_eq!(
        explained,
        json!({"detail": {
            "custom_analyzer": true,
            "charfilters": [],
            "tokenizer": {"name": "__anonymous__letter", "tokens": [with("Ab", "[41 62]")]},
            "tokenfilters": [{"name": "lowercase", "tokens": [with("ab", "[61 62]")]}],
        }})
    );
}

#[tokio::test]
async fn an_index_analyzes_with_its_fields_analyzers() {
    let index = unique_name("analyze");
    let body = json!({"mappings": {"properties": {
        "t": {"type": "text", "analyzer": "whitespace"},
        "k": {"type": "keyword"},
        "n": {"type": "long"},
    }}});
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    let path = format!("/{index}/_analyze");

    let text = analyze(&path, &json!({"field": "t", "text": ["A b", "C"]})).await;
    let keyword = analyze(&path, &json!({"field": "k", "text": ["A b", "C"]})).await;
    let missing = analyze(&path, &json!({"field": "nope", "text": "A"})).await;
    let named = analyze(&path, &json!({"analyzer": "keyword", "text": ["A", "B"]})).await;
    let explained = analyze(
        &path,
        &json!({"explain": true, "attributes": ["bytes"], "text": "A"}),
    )
    .await;
    let number = refused(
        "POST",
        &path,
        Some(&json!({"field": "n", "text": "1"}).to_string()),
    )
    .await;
    delete_index_quietly(&index).await;

    assert_eq!(
        text["tokens"],
        json!([
            token("A", 0, 1, "word", 0),
            token("b", 2, 3, "word", 1),
            token("C", 4, 5, "word", 102)
        ])
    );
    assert_eq!(
        keyword["tokens"],
        json!([token("A b", 0, 3, "word", 0), token("C", 4, 5, "word", 1)])
    );
    assert_eq!(
        missing["tokens"],
        json!([token("a", 0, 1, "<ALPHANUM>", 0)])
    );
    assert_eq!(
        named["tokens"],
        json!([token("A", 0, 1, "word", 0), token("B", 2, 3, "word", 101)])
    );
    assert_eq!(
        explained,
        json!({"detail": {"custom_analyzer": false, "analyzer": {"name": "default", "tokens": [
            {"token": "a", "start_offset": 0, "end_offset": 1, "type": "<ALPHANUM>", "position": 0, "bytes": "[61]"},
        ]}}})
    );
    assert_eq!(
        number,
        (
            400,
            "illegal_argument_exception".to_owned(),
            "Can't process field [n], Analysis requests are only supported on tokenized fields"
                .to_owned()
        )
    );
}

#[tokio::test]
async fn bad_requests_are_refused_as_opensearch_refuses_them() {
    let missing = unique_name("analyze-missing");
    let cases = [
        (
            "/_analyze",
            json!({"analyzer": "nope", "text": "a"}),
            "illegal_argument_exception",
            "failed to find global analyzer [nope]".to_owned(),
        ),
        (
            "/_analyze",
            json!({"tokenizer": "nope", "text": "a"}),
            "illegal_argument_exception",
            "failed to find global tokenizer under [nope]".to_owned(),
        ),
        (
            "/_analyze",
            json!({"tokenizer": "standard", "filter": ["nope"], "text": "a"}),
            "illegal_argument_exception",
            "failed to find global filter under [nope]".to_owned(),
        ),
        (
            "/_analyze",
            json!({"filter": ["stop"], "text": "a"}),
            "illegal_argument_exception",
            "Custom normalizer may not use filter [stop]".to_owned(),
        ),
        (
            "/_analyze",
            json!({"tokenizer": {"type": "standard", "max_token_length": 0}, "text": "a"}),
            "illegal_argument_exception",
            "maxTokenLength must be greater than zero".to_owned(),
        ),
        (
            "/_analyze",
            json!({"field": "f", "text": "a"}),
            "illegal_argument_exception",
            "analysis based on a specific field requires an index".to_owned(),
        ),
        (
            "/_analyze",
            json!({"text": []}),
            "action_request_validation_exception",
            "Validation Failed: 1: text is missing;".to_owned(),
        ),
        (
            "/_analyze",
            json!({"analyzer": "standard", "filter": ["lowercase"], "text": "a"}),
            "action_request_validation_exception",
            "Validation Failed: 1: cannot define extra components on a named analyzer;".to_owned(),
        ),
        (
            "/_analyze",
            json!({"text": "a", "bogus": 1}),
            "x_content_parse_exception",
            "[1:2] [analyze_request] unknown field [bogus]".to_owned(),
        ),
        (
            &format!("/{missing}/_analyze"),
            json!({"text": "a"}),
            "index_not_found_exception",
            format!("no such index [{missing}]"),
        ),
    ];
    for (path, body, kind, reason) in cases {
        let answer = refused("POST", path, Some(&body.to_string())).await;
        let status = if kind == "index_not_found_exception" {
            404
        } else {
            400
        };
        assert_eq!(answer, (status, kind.to_owned(), reason), "{path} {body}");
    }
}
