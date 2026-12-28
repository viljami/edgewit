use axum::http::Method;
use rstest::rstest;

use super::{check, fits};

fn asked(method: &Method, path: &str) -> Option<(u16, String)> {
    let checked = check(method, &path.parse().unwrap());
    let error = checked.err()?;
    Some((error.status().as_u16(), error.reason().to_owned()))
}

/// The path of each value that is refused, and the reason.
const REFUSED: &[(&str, &str, &str)] = &[
    (
        "GET",
        "/_cat/nodes?timeout=x",
        "failed to parse setting [NodesInfoRequest.timeout] with value [x] as a time value: unit is missing or unrecognized",
    ),
    (
        "GET",
        "/_cat/allocation/a?timeout=x",
        "failed to parse setting [NodesStatsRequest.timeout] with value [x] as a time value: unit is missing or unrecognized",
    ),
    (
        "DELETE",
        "/logs?timeout=x",
        "failed to parse setting [timeout] with value [x] as a time value: unit is missing or unrecognized",
    ),
    (
        "GET",
        "/_cat/segment_replication?shards=0,a",
        "For input string: \"a\"",
    ),
    ("HEAD", "/logs?flat_settings=x", FLAG),
    ("GET", "/_cluster/state/nodes?local=x", FLAG),
    (
        "GET",
        "/_cluster/state?ignore_unavailable=x",
        "Could not convert [ignore_unavailable] to boolean",
    ),
    (
        "GET",
        "/_cluster/state?wait_for_metadata_version=x",
        "Failed to parse long parameter [wait_for_metadata_version] with value [x]",
    ),
    (
        "GET",
        "/logs/_stats/docs?level=x",
        "level parameter must be one of [cluster] or [indices] or [shards] but was [x]",
    ),
    ("POST", "/_forcemerge?flush=x", FLAG),
    ("POST", "/_all/_cache/clear?query=x", FLAG),
    (
        "POST",
        "/_reindex?slices=0",
        "[slices] must be a positive integer or the string \"auto\", but was [0]",
    ),
    (
        "POST",
        "/logs/_update_by_query?slices=x",
        "[slices] must be a positive integer or the string \"auto\", but was [x]",
    ),
    (
        "POST",
        "/logs/_open?wait_for_active_shards=a",
        "cannot parse ActiveShardCount[a]",
    ),
    ("PUT", "/_snapshot/r?verify=x", FLAG),
    (
        "POST",
        "/_tasks/_cancel?parent_task_id=a",
        "malformed task id a",
    ),
    (
        "POST",
        "/_tasks/n:1/_cancel?nodes=a",
        "Validation Failed: 1: task id cannot be used together with node ids;",
    ),
];

const FLAG: &str = "Failed to parse value [x] as only [true] or [false] are allowed.";

#[test]
fn a_value_that_does_not_fit_is_refused() {
    for (method, path, reason) in REFUSED {
        let method: Method = method.parse().unwrap();

        assert_eq!(
            asked(&method, path),
            Some((400, (*reason).to_owned())),
            "{path}"
        );
    }
}

#[rstest]
#[case::nothing("POST", "/_reindex")]
#[case::parts("POST", "/_reindex?slices=1")]
#[case::automatic("POST", "/_reindex?slices=auto&scroll=1m&wait_for_active_shards=all")]
#[case::level("GET", "/_stats?level=Shards")]
#[case::shards("GET", "/_cat/segment_replication?shards=0,1,")]
#[case::another_method("GET", "/_ingest/pipeline/p?timeout=x")]
#[case::another_route("GET", "/_search?timeout=x")]
#[case::parent("POST", "/_tasks/n:1/_cancel?parent_task_id=n:1&nodes=")]
#[case::no_parent("POST", "/_tasks/n:1/_cancel?parent_task_id=")]
#[case::every_node("POST", "/_tasks/_cancel?nodes=a")]
fn other_requests_go_on(#[case] method: Method, #[case] path: &str) {
    assert_eq!(asked(&method, path), None);
}

#[rstest]
#[case::whole("_cat/nodes", "_cat/nodes", true)]
#[case::longer("_cat/nodes", "_cat/nodes/a", false)]
#[case::shorter("_cat/nodes", "_cat", false)]
#[case::rest("_nodes/**", "_nodes/a/b", true)]
#[case::no_rest("_nodes/**", "_nodes", true)]
#[case::other_rest("_nodes/**", "_node/a", false)]
#[case::index("*/_stats/**", "logs/_stats/docs", true)]
#[case::every_index("*/_stats/**", "_all/_stats", true)]
#[case::route("*/_stats/**", "_nodes/_stats", false)]
#[case::no_index("*", "", false)]
#[case::any_part("_nodes/?/stats", "_nodes/_local/stats", true)]
#[case::another_part("_nodes/?/stats", "_nodes/_local/info", false)]
fn a_path_fits_a_pattern(#[case] pattern: &str, #[case] path: &str, #[case] expected: bool) {
    assert_eq!(
        fits(pattern, &path.split('/').collect::<Vec<_>>()),
        expected
    );
}
