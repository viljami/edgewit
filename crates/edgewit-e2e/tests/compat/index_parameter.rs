//! The indices of a request in its parameter `index` instead of its path, as OpenSearch 3.10.1 reads them.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    delete_by_query::index_with_documents,
    index::delete_index_quietly,
    response::get,
};

/// What two equal requests may answer differently: the time taken, and the work of the cluster beside them.
const CHANGING: [&str; 4] = [
    "took",
    "number_of_pending_tasks",
    "number_of_in_flight_fetch",
    "task_max_waiting_in_queue_millis",
];

/// Asserts that `path` answers with the parameter `index` what it answers with the index in its place, `{}`.
async fn same(method: &str, path: &str, body: Option<&str>) {
    let index = index_with_documents("index-parameter").await;
    let (before, after) = path.split_once("{}").unwrap();
    let mark = if after.contains('?') { "&" } else { "?" };
    let bare = format!(
        "{}/{}",
        before.trim_end_matches('/'),
        after.trim_start_matches('/')
    );
    let bare = bare.trim_end_matches('/');

    let named = call(method, &format!("{before}{index}{after}"), body).await;
    let asked = call(method, &format!("{bare}{mark}index={index}"), body).await;

    delete_index_quietly(&index).await;
    let without_times = |(status, mut answer): (StatusCode, Value)| {
        if let Some(answer) = answer.as_object_mut() {
            for changing in CHANGING {
                answer.remove(changing);
            }
        }
        (status, answer)
    };
    assert_eq!(named.0, StatusCode::OK, "{}", named.1);
    assert_eq!(without_times(asked), without_times(named));
}

#[rstest]
#[case::search("/{}/_search", None)]
#[case::search_by_body("/{}/_search?size=1&sort=x", Some(r#"{"query":{"term":{"s":"b"}}}"#))]
#[case::count("/{}/_count", None)]
#[case::mapping("/{}/_mapping", None)]
#[case::field("/{}/_mapping/field/x", None)]
#[case::settings("/{}/_settings", None)]
#[case::setting("/{}/_settings/index.uuid", None)]
#[case::aliases("/{}/_alias", None)]
#[case::fields("/{}/_field_caps?fields=*", None)]
#[case::validation("/{}/_validate/query", None)]
#[case::shards("/{}/_search_shards", None)]
#[case::analysis("/{}/_analyze", Some(r#"{"field":"s","text":"A b"}"#))]
#[case::health("/_cluster/health/{}?level=indices", None)]
#[tokio::test]
async fn an_index_may_stand_in_a_parameter(#[case] path: &str, #[case] body: Option<&str>) {
    same("GET", path, body).await;
}

#[rstest]
#[case::refresh("/{}/_refresh", None)]
#[case::flush("/{}/_flush", None)]
#[case::caches("/{}/_cache/clear", None)]
#[case::documents("/{}/_mget", Some(r#"{"ids":["1","2"]}"#))]
#[case::searches(
    "/{}/_msearch",
    Some("{}\n{\"query\":{\"term\":{\"s\":\"b\"}},\"size\":0}\n")
)]
#[tokio::test]
async fn an_index_may_stand_in_a_parameter_of_a_post(
    #[case] path: &str,
    #[case] body: Option<&str>,
) {
    let index = index_with_documents("index-parameter").await;
    let named = path.replace("{}", &index);
    let asked = format!("{}?index={index}", path.replace("/{}", ""));

    let named = ok("POST", &named, body).await;
    let asked = ok("POST", &asked, body).await;

    delete_index_quietly(&index).await;
    let shards = |answer: &Value| (answer["_shards"].clone(), answer["docs"].clone());
    assert_eq!(shards(&asked), shards(&named));
    let hits = |answer: &Value| answer["responses"][0]["hits"]["total"].clone();
    assert_eq!(hits(&asked), hits(&named));
}

#[rstest]
#[case::indices("/_cat/indices?h=index")]
#[case::shards("/_cat/shards?h=index")]
#[case::recovery("/_cat/recovery?h=index")]
#[tokio::test]
async fn a_cat_shows_the_index_of_a_parameter(#[case] path: &str) {
    let index = index_with_documents("index-parameter").await;

    let shown = get(&format!("{path}&index={index}")).await;
    let text = shown.text().await.unwrap();

    delete_index_quietly(&index).await;
    assert!(text.lines().all(|line| line.trim() == index), "{text}");
    assert!(text.contains(&index), "{text}");
}

#[tokio::test]
async fn the_index_of_a_path_counts() {
    let index = index_with_documents("index-parameter").await;

    let found = ok(
        "GET",
        &format!("/{index}/_count?index=index-parameter-none"),
        None,
    )
    .await;

    delete_index_quietly(&index).await;
    assert_eq!(found["count"], 5);
}

#[rstest]
#[case::whole("/_cluster/state")]
#[case::a_part("/_cluster/state/metadata")]
#[tokio::test]
async fn the_cluster_state_calls_them_indices(#[case] path: &str) {
    let index = index_with_documents("index-parameter").await;
    let state = ok("GET", &format!("{path}?indices={index}"), None).await;

    delete_index_quietly(&index).await;
    let indices = state["metadata"]["indices"].as_object().unwrap();
    assert_eq!(indices.keys().collect::<Vec<_>>(), [&index]);
}

#[rstest]
#[case::aliases("/_cat/aliases", "")]
#[case::state("/_cluster/state/metadata", " -> did you mean [indices]?")]
#[tokio::test]
async fn a_path_that_has_no_index_takes_none(#[case] path: &str, #[case] hint: &str) {
    let answer = refused("GET", &format!("{path}?index=x"), None).await;

    let reason = format!("request [{path}] contains unrecognized parameter: [index]{hint}");
    assert_eq!(
        answer,
        (400, "illegal_argument_exception".to_owned(), reason)
    );
}

#[tokio::test]
async fn a_health_check_may_ask_for_a_node_that_takes_searches() {
    let path = "/_cluster/health?ensure_node_weighed_in=true";

    let anywhere = refused("GET", path, None).await;
    let (here, _) = call("GET", &format!("{path}&local=true"), None).await;

    let reason = "Validation Failed: 1: not a local request to ensure local node commissioned or weighed in;";
    let kind = "action_request_validation_exception".to_owned();
    assert_eq!(anywhere, (400, kind, reason.to_owned()));
    assert_eq!(here, StatusCode::OK);
    let wrong = json!("Failed to parse value [zz] as only [true] or [false] are allowed.");
    let (_, unreadable) = call("GET", "/_cluster/health?ensure_node_weighed_in=zz", None).await;
    assert_eq!(unreadable["error"]["reason"], wrong);
}
