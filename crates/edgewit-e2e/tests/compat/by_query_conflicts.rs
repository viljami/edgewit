//! `_delete_by_query`, `_update_by_query` and `_reindex` on documents written since the last refresh, as OpenSearch
//! 3.10.1 answers them: the first two leave such a document alone and report a conflict, the third copies what the
//! refresh saw.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Documents 1 to 3, of which 1 is changed and 2 is deleted after the last refresh. The index is hidden, so the
/// `POST /_refresh` of another test does not refresh it.
async fn changed_since_the_refresh() -> String {
    let name = unique_name("conflicts");
    let body = json!({
        "settings": {"number_of_replicas": 0, "refresh_interval": -1, "index.hidden": true},
        "mappings": {"properties": {"n": {"type": "long"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    for id in 1..=3 {
        let path = format!("/{name}/_doc/{id}");
        let (status, answer) = call("PUT", &path, Some(r#"{"n":1}"#)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    ok("POST", &format!("/{name}/_refresh"), None).await;
    ok("PUT", &format!("/{name}/_doc/1"), Some(r#"{"n":2}"#)).await;
    ok("DELETE", &format!("/{name}/_doc/2"), None).await;
    name
}

/// The ids and values of `n` that a search finds after a refresh.
async fn found(index: &str) -> Vec<(String, i64)> {
    ok("POST", &format!("/{index}/_refresh"), None).await;
    let answer = ok("GET", &format!("/{index}/_search?sort=_id"), None).await;
    let hits = answer["hits"]["hits"].as_array().unwrap().clone();
    let pair = |hit: &Value| {
        let n = hit["_source"]["n"].as_i64().unwrap();
        (hit["_id"].as_str().unwrap().to_owned(), n)
    };
    hits.iter().map(pair).collect()
}

#[rstest]
#[case::delete("_delete_by_query", (1, 0), &[("1", 2)])]
#[case::update("_update_by_query", (0, 1), &[("1", 2), ("3", 1)])]
#[tokio::test]
async fn a_document_changed_since_the_refresh_conflicts(
    #[case] api: &str,
    #[case] (deleted, updated): (u64, u64),
    #[case] left: &[(&str, i64)],
    #[values(false, true)] proceed: bool,
) {
    let index = changed_since_the_refresh().await;
    let conflicts = if proceed { "proceed" } else { "abort" };
    let path = format!("/{index}/{api}?conflicts={conflicts}");

    let (status, mut answer) = call("POST", &path, Some(r#"{"query":{"match_all":{}}}"#)).await;
    let after = found(&index).await;

    delete_index_quietly(&index).await;
    let failures = answer["failures"].as_array_mut().unwrap();
    for failure in failures.iter_mut() {
        assert!(failure["cause"]["index_uuid"].is_string(), "{failure}");
        failure["cause"]["index_uuid"] = "uuid".into();
    }
    let conflict = |id: &str, reason: &str| {
        json!({"index": index, "id": id, "status": 409, "cause": {
            "type": "version_conflict_engine_exception", "reason": reason, "index": index, "shard": "0",
            "index_uuid": "uuid",
        }})
    };
    let expected = [
        conflict(
            "1",
            "[1]: version conflict, required seqNo [0], primary term [1]. current document has seqNo [3] and primary term [1]",
        ),
        conflict(
            "2",
            "[2]: version conflict, required seqNo [1], primary term [1]. but no document was found",
        ),
    ];
    assert_eq!(*failures, if proceed { &[][..] } else { &expected[..] });
    assert_eq!(status.as_u16(), if proceed { 200 } else { 409 });
    assert_eq!(
        (&answer["total"], &answer["batches"]),
        (&json!(3), &json!(1))
    );
    assert_eq!(answer["version_conflicts"], 2);
    assert_eq!(answer["deleted"], deleted);
    assert_eq!(answer["updated"].as_u64().unwrap_or(0), updated);
    let after: Vec<(&str, i64)> = after.iter().map(|(id, n)| (id.as_str(), *n)).collect();
    assert_eq!(after, left);
}

#[tokio::test]
async fn a_reindex_copies_what_the_last_refresh_left() {
    let index = changed_since_the_refresh().await;
    let copy = unique_name("copy");
    let body = json!({"source": {"index": index}, "dest": {"index": copy}}).to_string();

    let answer = ok("POST", "/_reindex", Some(&body)).await;
    let copied = found(&copy).await;

    delete_index_quietly(&index).await;
    delete_index_quietly(&copy).await;
    assert_eq!(answer["created"], 3, "{answer}");
    let every = ["1", "2", "3"].map(|id| (id.to_owned(), 1));
    assert_eq!(copied, every);
}
