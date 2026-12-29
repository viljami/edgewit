//! Settings of a snapshot repository that are refused (ADR 0469). They are read before the repository's place, so
//! they can be compared with a server that has no `path.repo`.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{call::call, index::unique_name};

const NO_FLAG: &str = "Failed to parse value [x] as only [true] or [false] are allowed.";

async fn put(name: &str, setting: &str, value: &str) -> (u16, Value) {
    let body = json!({"type": "fs", "settings": {"location": "a", setting: value}});
    let path = format!("/_snapshot/{name}");
    let (status, body) = call("PUT", &path, Some(&body.to_string())).await;
    (status.as_u16(), body["error"].clone())
}

#[rstest]
#[case::readonly("readonly", "x", NO_FLAG)]
#[case::compress("compress", "x", NO_FLAG)]
#[case::cached("cache_repository_data", "x", NO_FLAG)]
#[case::snapshots(
    "max_snapshot_bytes_per_sec",
    "x",
    "failed to parse setting [max_snapshot_bytes_per_sec] with value [x] as a size in bytes: unit is missing or \
     unrecognized"
)]
#[case::restores(
    "max_restore_bytes_per_sec",
    "5",
    "failed to parse setting [max_restore_bytes_per_sec] with value [5] as a size in bytes: unit is missing or \
     unrecognized"
)]
#[tokio::test]
async fn a_wrong_value_makes_no_repository(
    #[case] setting: &str,
    #[case] value: &str,
    #[case] why: &str,
) {
    let name = unique_name("repository");
    let (status, error) = put(&name, setting, value).await;
    assert_eq!(status, 500, "{error}");
    assert_eq!(error["type"], "repository_exception");
    assert_eq!(
        error["reason"],
        format!("[{name}] failed to create repository")
    );
    assert_eq!(error["caused_by"]["type"], "illegal_argument_exception");
    assert_eq!(error["caused_by"]["reason"], why);
}

#[tokio::test]
async fn only_the_server_makes_a_system_repository() {
    let name = unique_name("repository");
    let (status, error) = put(&name, "system_repository", "true").await;
    assert_eq!(status, 500, "{error}");
    assert_eq!(
        error["reason"],
        format!(
            "[{name}] setting system_repository cannot provide system repository setting; this setting is managed by \
             OpenSearch"
        )
    );
    let (status, error) = put(&name, "remote_store_index_shallow_copy", "x").await;
    assert_eq!(status, 400, "{error}");
    assert_eq!(error["reason"], NO_FLAG);
}
