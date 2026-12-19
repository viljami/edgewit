//! `_validate/query` and `_explain`, as OpenSearch 3.10.1 answers them: whether a query is valid and how Lucene
//! shows it, and how one document's score is computed.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/validate/>
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/explain/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index of two documents, each refreshed on its own, as OpenSearch numbers each one 0 in its own segment.
async fn two_documents(prefix: &str) -> String {
    let index = unique_name(prefix);
    let body = json!({"mappings": {"properties": {
        "t": {"type": "text"},
        "k": {"type": "keyword"},
        "n": {"type": "long"},
    }}});
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    for (id, doc) in [
        ("1", json!({"t": "quick brown fox", "k": "a", "n": 5})),
        ("2", json!({"t": "quick quick dog", "k": "b", "n": 7})),
    ] {
        let path = format!("/{index}/_doc/{id}?refresh=true");
        let (status, _) = call("PUT", &path, Some(&doc.to_string())).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    index
}

async fn validate(index: &str, params: &str, body: &Value) -> Value {
    let path = format!("/{index}/_validate/query?explain=true{params}");
    ok("POST", &path, Some(&body.to_string())).await
}

#[tokio::test]
async fn validate_shows_each_query_as_lucene_does() {
    let index = two_documents("validate").await;

    let text = validate(&index, "", &json!({"query": {"match": {"t": "Quick Fox"}}})).await;
    let bool = validate(
        &index,
        "",
        &json!({"query": {"bool": {"must": {"term": {"t": "x"}}, "filter": {"range": {"n": {"gte": 1, "lt": 9}}}}}}),
    )
    .await;
    let url = ok(
        "GET",
        &format!("/{index}/_validate/query?explain=true&q=t:quick%20AND%20k:a&all_shards=true"),
        None,
    )
    .await;
    let url_and_body = refused(
        "POST",
        &format!("/{index}/_validate/query?q=k:a"),
        Some(r#"{"query":{"match_all":{}}}"#),
    )
    .await;
    let everything = ok(
        "POST",
        &format!("/{index}/_validate/query?explain=true"),
        None,
    )
    .await;
    let no_query = refused("POST", &format!("/{index}/_validate/query"), Some("{}")).await;
    let plain = ok("GET", &format!("/{index}/_validate/query"), None).await;
    delete_index_quietly(&index).await;

    let shards = json!({"total": 1, "successful": 1, "failed": 0});
    let explained = |shard: Option<u64>, explanation: &str| {
        let mut entry = json!({"index": index, "valid": true, "explanation": explanation});
        if let Some(shard) = shard {
            entry["shard"] = shard.into();
        }
        json!({"_shards": shards, "valid": true, "explanations": [entry]})
    };
    assert_eq!(text, explained(None, "t:quick t:fox"));
    assert_eq!(
        bool,
        explained(
            None,
            "+t:x #ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=n:[1 TO 8], dvQuery=n:[1 TO 8]), approximationQuery=Approximate(n:[1 TO 8]))"
        )
    );
    assert_eq!(url, explained(Some(0), "+t:quick +ConstantScore(k:a)"));
    assert_eq!(
        everything,
        explained(
            None,
            "ApproximateScoreQuery(originalQuery=*:*, approximationQuery=Approximate(*:*))"
        )
    );
    assert_eq!(plain, json!({"_shards": shards, "valid": true}));
    assert_eq!(
        no_query,
        (
            400,
            "action_request_validation_exception".to_owned(),
            "Validation Failed: 1: query cannot be null;".to_owned()
        )
    );
    assert_eq!(
        url_and_body,
        (
            400,
            "illegal_argument_exception".to_owned(),
            format!("request [/{index}/_validate/query] contains unrecognized parameter: [q]")
        )
    );
}

#[tokio::test]
async fn validate_answers_invalid_queries_with_valid_false() {
    let index = two_documents("validate-bad").await;
    let path = format!("/{index}/_validate/query");

    let unknown = ok("POST", &path, Some(r#"{"query":{"bogus":{}}}"#)).await;
    let extra = ok("POST", &path, Some(r#"{"size":1}"#)).await;
    let explained = validate(&index, "", &json!({"query": {"bogus": {}}})).await;
    let shard = validate(&index, "", &json!({"query": {"term": {"n": "abc"}}})).await;
    let missing = refused(
        "GET",
        &format!("/{}/_validate/query", unique_name("validate-missing")),
        None,
    )
    .await;
    let param = refused("GET", &format!("{path}?zz=1"), None).await;
    delete_index_quietly(&index).await;

    assert_eq!(unknown, json!({"valid": false}));
    assert_eq!(extra, json!({"valid": false}));
    assert_eq!(explained["valid"], false);
    assert!(
        explained["error"]
            .as_str()
            .is_some_and(|error| error.starts_with("ParsingException[unknown query [bogus]]")),
        "{explained}"
    );
    assert_eq!(shard["valid"], false);
    assert_eq!(shard["_shards"]["failed"], 0);
    let error = shard["explanations"][0]["error"]
        .as_str()
        .unwrap_or_default();
    assert!(
        error.starts_with(&format!("[{index}/"))
            && error.contains(
                r#"QueryShardException[failed to create query: For input string: "abc"]"#
            ),
        "{shard}"
    );
    assert_eq!(missing.0, 404);
    assert_eq!(missing.1, "index_not_found_exception");
    assert_eq!(param.0, 400);
    assert_eq!(
        param.2,
        format!("request [/{index}/_validate/query] contains unrecognized parameter: [zz]")
    );
}

fn leaf(value: impl Into<Value>, description: &str) -> Value {
    json!({"value": value.into(), "description": description, "details": []})
}

fn node(value: impl Into<Value>, description: &str, details: Vec<Value>) -> Value {
    json!({"value": value.into(), "description": description, "details": Value::Array(details)})
}

/// ln 2, the idf of a term in one of two documents, as OpenSearch shows the `f32`.
fn ln_2() -> f64 {
    "0.6931472".parse().unwrap_or_default()
}

/// Lucene's BM25 explanation of one term, or of a phrase when `freq` is `phraseFreq=...`.
fn weight(term: &str, score: f64, boost: Option<f64>, idf: Value, tf: f64, freq: Value) -> Value {
    let count = freq["value"].as_f64().unwrap_or_default();
    let mut parts = Vec::new();
    if let Some(boost) = boost {
        parts.push(leaf(boost, "boost"));
    }
    parts.push(idf);
    parts.push(node(
        tf,
        "tf, computed as freq / (freq + k1 * (1 - b + b * dl / avgdl)) from:",
        vec![
            freq,
            leaf(1.2, "k1, term saturation parameter"),
            leaf(0.75, "b, length normalization parameter"),
            leaf(3.0, "dl, length of field"),
            leaf(3.0, "avgdl, average length of field"),
        ],
    ));
    node(
        score,
        &format!("weight(t:{term} in 0) [PerFieldSimilarity], result of:"),
        vec![node(
            score,
            &format!("score(freq={count:.1}), computed as boost * idf * tf from:"),
            parts,
        )],
    )
}

fn idf(value: f64, containing: u64) -> Value {
    node(
        value,
        "idf, computed as log(1 + (N - n + 0.5) / (n + 0.5)) from:",
        vec![
            leaf(containing, "n, number of documents containing term"),
            leaf(2, "N, total number of documents with field"),
        ],
    )
}

async fn explain(index: &str, id: &str, body: &Value) -> Value {
    let path = format!("/{index}/_explain/{id}");
    ok("POST", &path, Some(&body.to_string())).await
}

#[tokio::test]
async fn explain_shows_how_bm25_scores_a_document() {
    let index = two_documents("explain").await;

    let terms = explain(
        &index,
        "2",
        &json!({"query": {"match": {"t": {"query": "quick dog", "boost": 2}}}}),
    )
    .await;
    let phrase = explain(
        &index,
        "2",
        &json!({"query": {"match_phrase": {"t": "quick dog"}}}),
    )
    .await;
    let mixed = explain(
        &index,
        "2",
        &json!({"query": {"bool": {"must": [{"match": {"t": "dog"}}], "should": [{"term": {"k": "b"}}]}}}),
    )
    .await;
    delete_index_quietly(&index).await;

    let freq = |value: f64| leaf(value, "freq, occurrences of term within document");
    let answer = |explanation: Value| json!({"_index": index, "_id": "2", "matched": true, "explanation": explanation});
    assert_eq!(
        terms,
        answer(node(
            0.858_035_7,
            "sum of:",
            vec![
                weight(
                    "quick",
                    0.227_901_95,
                    Some(2.0),
                    idf(0.182_321_56, 2),
                    0.625,
                    freq(2.0)
                ),
                weight(
                    "dog",
                    0.630_133_75,
                    Some(2.0),
                    idf(ln_2(), 1),
                    0.454_545_44,
                    freq(1.0)
                ),
            ]
        ))
    );
    assert_eq!(
        phrase,
        answer(weight(
            "\"quick dog\"",
            0.397_940_3,
            None,
            node(
                0.875_468_73,
                "idf, sum of:",
                vec![idf(0.182_321_56, 2), idf(ln_2(), 1)]
            ),
            0.454_545_44,
            leaf(1.0, "phraseFreq=1.0"),
        ))
    );
    assert_eq!(mixed["matched"], true);
    assert_eq!(mixed["explanation"]["value"], json!(1.315_066_8));
    assert_eq!(mixed["explanation"]["description"], "sum of:");
    assert_eq!(
        mixed["explanation"]["details"][0],
        weight(
            "dog",
            0.315_066_87,
            None,
            idf(ln_2(), 1),
            0.454_545_44,
            freq(1.0)
        )
    );
}

#[tokio::test]
async fn explain_answers_misses_and_bad_requests() {
    let index = two_documents("explain-miss").await;
    let path = format!("/{index}/_explain");

    let filter = explain(
        &index,
        "2",
        &json!({"query": {"bool": {"filter": {"term": {"k": "b"}}}}}),
    )
    .await;
    let miss = ok("GET", &format!("{path}/1?q=k:b"), None).await;
    let absent = call("GET", &format!("{path}/9?q=k:a"), None).await;
    let body_wins = refused("POST", &format!("{path}/1?q=k:a"), Some("{}")).await;
    let no_query = refused("POST", &format!("{path}/1"), Some("{}")).await;
    let extra = refused(
        "POST",
        &format!("{path}/1"),
        Some(r#"{"query":{"match_all":{}},"size":1}"#),
    )
    .await;
    let missing = refused(
        "GET",
        &format!("/{}/_explain/1?q=k:a", unique_name("explain-missing")),
        None,
    )
    .await;
    delete_index_quietly(&index).await;

    assert_eq!(
        filter,
        json!({"_index": index, "_id": "2", "matched": true, "explanation": leaf(0.0, "ConstantScore(k:b)^0.0")})
    );
    assert_eq!(
        miss,
        json!({"_index": index, "_id": "1", "matched": false,
               "explanation": leaf(0.0, "ConstantScore(k:b) doesn't match id 0")})
    );
    assert_eq!(
        absent,
        (
            StatusCode::NOT_FOUND,
            json!({"_index": index, "_id": "9", "matched": false})
        )
    );
    assert_eq!(body_wins, no_query);
    assert_eq!(
        no_query,
        (
            400,
            "action_request_validation_exception".to_owned(),
            "Validation Failed: 1: query is missing;".to_owned()
        )
    );
    assert_eq!(
        extra,
        (
            400,
            "parsing_exception".to_owned(),
            "request does not support [size]".to_owned()
        )
    );
    assert_eq!(missing.0, 404);
    assert_eq!(missing.1, "index_not_found_exception");
}
