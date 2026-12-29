//! `_remotestore/_restore` and `_remotestore/stats` on a server without remote-backed storage: what they accept and
//! how they answer. `edgewit/tests/cluster/remote_store.rs` covers a server that has it.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/remote-store/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

const RESTORE: &str = "/_remotestore/_restore";
const METADATA: &str = "/_remotestore/metadata";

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

#[rstest]
#[case::an_index("", json!([0, 2]))]
#[case::a_shard("/1", json!([1, 1]))]
#[case::a_shard_it_does_not_have("/9", json!([9, 1]))]
#[case::a_number_below_zero("/-1", json!([-1, 1]))]
#[tokio::test]
async fn an_index_kept_on_its_nodes_has_no_remote_store_metadata(
    #[case] shard: &str,
    #[case] told: Value,
) {
    let name = unique_name("no-remote-metadata");
    let settings = json!({"settings": {"number_of_shards": 2, "number_of_replicas": 0}});
    let created = put_index(&name, Some(&settings)).await;
    assert!(created.status().is_success());

    let by_name = ok("GET", &format!("{METADATA}/{name}{shard}"), None).await;
    let by_pattern = ok("GET", &format!("{METADATA}/{name}*{shard}"), None).await;

    delete_index_quietly(&name).await;
    let failure = json!({
        "shard": told[0],
        "index": name,
        "status": "INTERNAL_SERVER_ERROR",
        "reason": {"type": "illegal_state_exception", "reason": "Remote store not enabled for index"},
    });
    let expected = json!({
        "_shards": {"total": told[1], "successful": 0, "failed": told[1], "failures": [failure]},
        "indices": {},
    });
    assert_eq!((&by_name, &by_pattern), (&expected, &expected));
}

#[tokio::test]
async fn remote_store_metadata_of_nothing() {
    let answer = ok("GET", &format!("{METADATA}/no-such-remote-*"), None).await;
    assert_eq!(
        answer,
        json!({"_shards": {"total": 0, "successful": 0, "failed": 0}, "indices": {}})
    );
    for names in ["no-such-index", "no-such-index,no-other"] {
        let (status, kind, reason) = refused("GET", &format!("{METADATA}/{names}"), None).await;
        assert_eq!((status, kind.as_str()), (404, "index_not_found_exception"));
        assert_eq!(reason, format!("no such index [{names}]"));
    }
}

#[tokio::test]
async fn remote_store_metadata_refuses_what_it_cannot_read() {
    let name = unique_name("refused-remote-metadata");
    assert!(put_index(&name, None).await.status().is_success());
    let path = format!("{METADATA}/{name}");
    let no_number = refused("GET", &format!("{path}/x"), None).await;
    let unknown = refused("GET", &format!("{path}?local=true"), None).await;
    ok("POST", &format!("/{name}/_close"), None).await;
    let closed = refused("GET", &path, None).await;
    let skipped = ok("GET", &format!("{path}*"), None).await;

    delete_index_quietly(&name).await;
    let expect = |kind: &str, reason: &str| (400, kind.to_owned(), reason.to_owned());
    assert_eq!(
        no_number,
        expect("number_format_exception", "For input string: \"x\"")
    );
    assert_eq!(
        unknown,
        expect(
            "illegal_argument_exception",
            &format!("request [{path}] contains unrecognized parameter: [local]")
        )
    );
    assert_eq!(closed, expect("index_closed_exception", "closed"));
    assert_eq!(skipped["_shards"]["total"], 0);
}
