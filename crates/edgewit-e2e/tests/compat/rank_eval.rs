//! `_rank_eval` as OpenSearch 3.10.1 answers it (ADR 0262). What it refuses in detail, and the scores of every metric, are in
//! the tests of `edgewit-core`.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/rank-eval/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
    stored_scripts::answers,
};

/// `{prefix}-dogs` with six documents, of which five have the word `quick`.
async fn dogs() -> String {
    let prefix = unique_name("rated");
    let index = format!("{prefix}-dogs");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"t": {"type": "text"}, "n": {"type": "integer"}}},
    });
    let created = put_index(&index, Some(&body)).await.status();
    assert_eq!(created, StatusCode::OK);
    let texts = [
        "quick",
        "quick fox",
        "quick brown fox",
        "lazy quick brown dog",
        "dog of no speed",
        "quick lazy sleepy old dog",
    ];
    for (n, text) in texts.iter().enumerate() {
        let path = format!("/{index}/_doc/{}?refresh=true", n + 1);
        let body = json!({"t": text, "n": n}).to_string();
        let (status, _) = call("PUT", &path, Some(&body)).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    prefix
}

/// The request `id`: documents with the word `quick`, of which 1 is rated 3, 2 is 0, 4 is 2, and 5, which has not the word,
/// is 1.
fn quick(id: &str) -> Value {
    let rated = |id: &str, rating: i32| json!({"_index": "P-dogs", "_id": id, "rating": rating});
    json!({
        "id": id,
        "request": {"query": {"match": {"t": "quick"}}},
        "ratings": [rated("1", 3), rated("2", 0), rated("4", 2), rated("5", 1)],
    })
}

/// [`quick`] with the parameters `more`.
fn quick_with(more: &Value) -> Value {
    let mut request = quick("q");
    for (name, value) in more.as_object().unwrap() {
        request[name] = value.clone();
    }
    request
}

const PATH: &str = "/P-dogs/_rank_eval";

#[rstest]
#[case::precision("precision", json!({"precision": {}}))]
#[case::precision_of_rated("precision_of_rated", json!({"precision": {"k": 3, "relevant_rating_threshold": 2, "ignore_unlabeled": true}}))]
#[case::recall("recall", json!({"recall": {"k": 2}}))]
#[case::reciprocal_rank("reciprocal_rank", json!({"mean_reciprocal_rank": {"relevant_rating_threshold": 8}}))]
#[case::dcg("dcg", json!({"dcg": {}}))]
#[case::normalized("normalized", json!({"dcg": {"normalize": true, "unknown_doc_rating": 1, "k": 3}}))]
#[case::expected("expected", json!({"expected_reciprocal_rank": {"maximum_relevance": 3}}))]
#[tokio::test]
async fn a_ranking_is_measured(#[case] name: &str, #[case] metric: Value) {
    let prefix = dogs().await;
    let body = json!({"requests": [quick("q")], "metric": metric});
    let shown = answers(&prefix, &[("POST", PATH, Some(body))]).await;
    delete_index_quietly(&format!("{prefix}-dogs")).await;
    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("a_ranking_is_measured", shown);
    });
}

#[tokio::test]
async fn several_requests_have_their_mean() {
    let prefix = dogs().await;
    let metric = json!({"precision": {}});
    let dog = json!({
        "id": "dog", "ratings": [{"_index": "P-dogs", "_id": "5", "rating": 1}],
        "request": {"query": {"match": {"t": "dog"}}, "_source": ["t"], "size": 1, "from": 1, "sort": ["n"], "version": true},
        "summary_fields": ["n"],
    });
    let templates =
        json!([{"id": "word", "template": {"source": {"query": {"match": {"t": "{{w}}"}}}}}]);
    let made = json!({"id": "made", "ratings": [], "template_id": "word", "params": {"w": "fox"}});
    let body = |requests: Value| Some(json!({"requests": requests, "metric": metric}));
    let shown = answers(
        &prefix,
        &[
            ("GET", PATH, body(json!([quick("quick"), dog]))),
            (
                "POST",
                PATH,
                body(json!([
                    quick("same"),
                    quick_with(&json!({"id": "same", "ratings": []}))
                ])),
            ),
            (
                "POST",
                PATH,
                body(json!([quick_with(&json!({"summary_fields": "t"}))])),
            ),
            (
                "POST",
                PATH,
                Some(json!({"templates": templates, "requests": [made], "metric": metric})),
            ),
        ],
    )
    .await;
    delete_index_quietly(&format!("{prefix}-dogs")).await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn indices_and_options_are_those_of_the_url() {
    let prefix = dogs().await;
    let body = Some(json!({"requests": [quick("q")], "metric": {"precision": {"k": 1}}}));
    let paths = [
        "/P-*/_rank_eval?search_type=dfs_query_then_fetch",
        "/P-dogs,P-none/_rank_eval?ignore_unavailable=true",
        "/P-none*/_rank_eval",
        "/P-dogs/_rank_eval?filter_path=metric_score",
        "/P-dogs/_rank_eval?search_type=x",
        "/P-dogs/_rank_eval?expand_wildcards=x",
        "/P-dogs/_rank_eval?routing=1",
    ];
    let requests = paths.map(|path| ("POST", path, body.clone()));
    let shown = answers(&prefix, &requests).await;
    // An index that is not there fails each search on its own.
    let path = "/P-dogs,P-none/_rank_eval?filter_path=metric_score,failures.q.error.type,failures.q.error.reason";
    let failed = answers(&prefix, &[("POST", path, body)]).await;
    delete_index_quietly(&format!("{prefix}-dogs")).await;
    assert_json_snapshot!([shown, failed].concat());
}
