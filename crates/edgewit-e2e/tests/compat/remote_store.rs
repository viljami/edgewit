//! `_remotestore/_restore` and `_remotestore/stats` on a server without remote-backed storage: what they accept and
//! how they answer. `edgewit/tests/cluster/remote_store.rs` covers a server that has it.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/remote-store/index/>

use rstest::rstest;
use serde_json::json;

use crate::{
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

const RESTORE: &str = "/_remotestore/_restore";

#[rstest]
#[case::a_list(true)]
#[case::a_string_with_commas(false)]
#[tokio::test]
async fn a_restore_answers_for_the_indices_that_exist(#[case] list: bool) {
    let name = unique_name("restored");
    let settings = json!({"settings": {"number_of_shards": 2, "number_of_replicas": 0}});
    let created = put_index(&name, Some(&settings)).await;
    assert!(created.status().is_success());
    let body = if list {
        json!({"indices": [name, "no-such-index", format!("{name},no-such-index")]})
    } else {
        json!({"indices": format!("{name},no-such-index")})
    };

    let answer = ok("POST", RESTORE, Some(&body.to_string())).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        answer,
        json!({"remote_store": {
            "snapshot": "remote_store",
            "indices": [name],
            "shards": {"total": 2, "failed": 0, "successful": 2},
        }})
    );
}

#[tokio::test]
async fn all_shards_of_an_open_index_are_not_restored() {
    let name = unique_name("restored-open");
    assert!(put_index(&name, None).await.status().is_success());
    let body = json!({"indices": [name]}).to_string();

    let refusal = refused(
        "POST",
        "/_remotestore/_restore?restore_all_shards=true",
        Some(&body),
    )
    .await;

    delete_index_quietly(&name).await;
    let reason = format!(
        "cannot restore index [{name}] because an open index with same name/uuid already exists in the cluster. Close \
         the existing index."
    );
    assert_eq!(refusal, (500, "illegal_state_exception".to_owned(), reason));
}

#[rstest]
#[case::no_body("", None, "Validation Failed: 1: indices are missing;")]
#[case::no_name(
    "",
    Some(r#"{"indices":[]}"#),
    "Validation Failed: 1: indices are missing;"
)]
#[case::not_an_object("", Some("[]"), "Validation Failed: 1: indices are missing;")]
#[case::unknown_key("", Some(r#"{"index":"a"}"#), "Unknown parameter index")]
#[case::not_names(
    "",
    Some(r#"{"indices":5}"#),
    "malformed indices section, should be an array of strings"
)]
#[case::not_a_boolean(
    "?wait_for_completion=x",
    Some(r#"{"indices":"a"}"#),
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::unknown_parameter(
    "?foo=1",
    Some(r#"{"indices":"a"}"#),
    "request [/_remotestore/_restore] contains unrecognized parameter: [foo]"
)]
#[tokio::test]
async fn a_restore_is_refused(
    #[case] params: &str,
    #[case] body: Option<&str>,
    #[case] expected: &str,
) {
    let (status, _, reason) = refused("POST", &format!("{RESTORE}{params}"), body).await;

    assert_eq!((status, reason.as_str()), (400, expected));
}

#[rstest]
#[case::an_index("")]
#[case::a_shard("/0")]
#[case::a_shard_it_does_not_have("/9")]
#[case::no_shard("/x")]
#[tokio::test]
async fn an_index_kept_on_its_nodes_has_no_remote_store_statistics(#[case] shard: &str) {
    let name = unique_name("no-remote-stats");
    assert!(put_index(&name, None).await.status().is_success());

    let answer = ok("GET", &format!("/_remotestore/stats/{name}{shard}"), None).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        answer,
        json!({"_shards": {"total": 0, "successful": 0, "failed": 0}, "indices": {}})
    );
}

#[tokio::test]
async fn remote_store_statistics_need_an_index_that_exists() {
    let (status, kind, reason) = refused("GET", "/_remotestore/stats/no-such-index", None).await;

    assert_eq!((status, kind.as_str()), (404, "index_not_found_exception"));
    assert_eq!(reason, "no such index [no-such-index]");
}
