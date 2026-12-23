//! Background requests in a cluster: which requests they are, the parts' requests and the merged outcome.

use axum::http::Uri;
use rstest::rstest;
use serde_json::json;

use super::{action, asked, counted, last, merged, replaced};

#[rstest]
#[case::delete("/logs/_delete_by_query?wait_for_completion=false", true)]
#[case::update("/a,b/_update_by_query?refresh=true&wait_for_completion=false", true)]
#[case::reindex("/_reindex?wait_for_completion=false", true)]
#[case::last_counts("/_reindex?wait_for_completion=false&wait_for_completion=true", false)]
#[case::waits("/_reindex", false)]
#[case::refresh("/logs/_refresh?wait_for_completion=false", false)]
fn only_a_by_query_or_reindex_that_does_not_wait_runs_in_the_background(
    #[case] uri: &str,
    #[case] background: bool,
) {
    assert_eq!(asked(&uri.parse::<Uri>().expect("uri")), background);
}

#[test]
fn each_kind_runs_as_its_opensearch_action() {
    assert_eq!(
        action("/logs/_delete_by_query"),
        Some("indices:data/write/delete/byquery")
    );
    assert_eq!(
        action("/logs/_update_by_query/"),
        Some("indices:data/write/update/byquery")
    );
    assert_eq!(action("/_reindex"), Some("indices:data/write/reindex"));
    assert_eq!(action("/logs/_search"), None);
}

#[test]
fn a_parameter_is_replaced_and_the_others_kept() {
    let uri: Uri = "/logs/_delete_by_query?wait_for_completion=false&conflicts=proceed"
        .parse()
        .expect("uri");

    let replaced = replaced(&uri, "wait_for_completion", "true").expect("uri");

    assert_eq!(
        replaced.to_string(),
        "/logs/_delete_by_query?conflicts=proceed&wait_for_completion=true"
    );
    assert_eq!(last(&replaced, "conflicts").as_deref(), Some("proceed"));
}

#[test]
fn the_parts_add_up_and_the_first_error_wins() {
    let parts = vec![
        Ok(json!({"took": 5, "total": 2, "deleted": 2, "failures": [], "timed_out": false})),
        Ok(
            json!({"took": 9, "total": 3, "deleted": 1, "failures": [{"id": "x"}], "timed_out": false}),
        ),
    ];
    let failed = vec![
        Ok(json!({"total": 1})),
        Err(json!({"type": "index_not_found_exception"})),
        Err(json!({"type": "other"})),
    ];

    assert_eq!(
        merged(parts),
        Ok(
            json!({"took": 9, "total": 5, "deleted": 3, "failures": [{"id": "x"}], "timed_out": false})
        )
    );
    assert_eq!(
        merged(failed),
        Err(json!({"type": "index_not_found_exception"}))
    );
}

#[test]
fn the_status_has_the_counters_of_the_merged_response() {
    let response = json!({
        "total": 7, "created": 1, "updated": 2, "deleted": 3, "batches": 4, "version_conflicts": 5, "noops": 6
    });
    let status = counted(&response);
    assert_eq!((status.total, status.created, status.updated), (7, 1, 2));
    assert_eq!((status.deleted, status.batches), (3, 4));
    assert_eq!((status.version_conflicts, status.noops), (5, 6));
}
