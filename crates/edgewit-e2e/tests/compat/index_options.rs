//! `ignore_unavailable` and `allow_no_indices` on the endpoints that take an index expression, as OpenSearch 3.10.1
//! answers (ADR 0207).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/index/>

use std::collections::BTreeMap;

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{changing_cluster, delete_index_quietly, put_index, unique_name},
};

/// What each request names and says: `ID-open` and `ID-closed` are there, `ID-no` is not.
const REQUESTS: [&str; 11] = [
    "ID-no,ID-open?ignore_unavailable=true",
    "ID-no?ignore_unavailable=true",
    "ID-no?ignore_unavailable=true&allow_no_indices=false",
    "ID-closed?ignore_unavailable=true",
    "ID-no*?ignore_unavailable=true",
    "ID-no*?allow_no_indices=true",
    "ID-no*?allow_no_indices=false",
    "ID-no*,ID-open?allow_no_indices=false",
    "ID-open?ignore_unavailable=false&allow_no_indices=false",
    "ID-open?ignore_unavailable=x",
    "ID-open?allow_no_indices=x",
];

/// The indices of the test `id` that `answer` names, or its number of shards, or why it was refused.
fn seen(id: &str, status: StatusCode, answer: &Value) -> Value {
    if let Some(reason) = answer["error"]["reason"].as_str() {
        return json!([status.as_u16(), reason.replace(id, "ID")]);
    }
    let shards = answer["_shards"]["total"].as_u64();
    let text = answer.to_string();
    let mut named: Vec<String> = ["open", "closed"]
        .into_iter()
        .filter(|end| text.contains(&format!("\"{id}-{end}\"")))
        .map(str::to_owned)
        .collect();
    named.extend(shards.map(|shards| format!("{shards} shards")));
    json!([status.as_u16(), named.join(" ")])
}

#[rstest]
#[case::alias("alias", "GET", "/INDEX/_alias", None)]
#[case::block("block", "PUT", "/INDEX/_block/write", None)]
#[case::cache("cache", "POST", "/INDEX/_cache/clear", None)]
#[case::cat("cat", "GET", "/_cat/indices/INDEX", None)]
#[case::close("close", "POST", "/INDEX/_close", None)]
#[case::count("count", "GET", "/INDEX/_count", None)]
#[case::delete("delete", "DELETE", "/INDEX", None)]
#[case::field_caps("field_caps", "GET", "/INDEX/_field_caps", None)]
#[case::flush("flush", "POST", "/INDEX/_flush", None)]
#[case::forcemerge("forcemerge", "POST", "/INDEX/_forcemerge", None)]
#[case::open("open", "POST", "/INDEX/_open", None)]
#[case::put_mapping(
    "put_mapping",
    "PUT",
    "/INDEX/_mapping",
    Some(r#"{"properties":{"new":{"type":"long"}}}"#)
)]
#[case::put_settings(
    "put_settings",
    "PUT",
    "/INDEX/_settings",
    Some(r#"{"index.priority":7}"#)
)]
#[case::recovery("recovery", "GET", "/INDEX/_recovery", None)]
#[case::refresh("refresh", "POST", "/INDEX/_refresh", None)]
#[case::search("search", "GET", "/INDEX/_search", None)]
#[case::settings("settings", "GET", "/INDEX/_settings", None)]
#[case::state("state", "GET", "/_cluster/state/metadata/INDEX", None)]
#[case::stats("stats", "GET", "/INDEX/_stats", None)]
#[case::validate("validate", "GET", "/INDEX/_validate/query", None)]
#[tokio::test]
async fn index_options(
    #[case] name: &str,
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Option<&str>,
) {
    let mut answers = BTreeMap::new();
    for request in REQUESTS {
        let id = unique_name("options");
        for end in ["open", "closed"] {
            let create = json!({"settings": {"index.number_of_replicas": 0}});
            let created = put_index(&format!("{id}-{end}"), Some(&create)).await;
            assert_eq!(created.status(), 200, "{id}-{end}");
        }
        ok("POST", &format!("/{id}-closed/_close"), None).await;
        let (index, query) = request.split_once('?').unwrap();
        let more = match name {
            "cat" => "&format=json",
            "field_caps" => "&fields=_id",
            _ => "",
        };
        let sent = format!("{path}?{query}{more}").replace("INDEX", index);
        let changing = changing_cluster().await;
        let (status, answer) = call(method, &sent.replace("ID", &id), body).await;
        drop(changing);
        answers.insert(request, seen(&id, status, &answer));
        for end in ["open", "closed"] {
            delete_index_quietly(&format!("{id}-{end}")).await;
        }
    }

    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("index_options", answers);
    });
}
