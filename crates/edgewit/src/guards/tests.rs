use axum::http::Method;
use rstest::rstest;

use super::{Change, Guards, lifts_a_block};

fn indices(expr: &str) -> Change {
    Change::Indices(expr.to_owned())
}

#[rstest]
#[case::a_document("PUT", "/logs/_doc/1", Some(Change::Cluster))]
#[case::a_document_delete("DELETE", "/logs/_doc/1", Some(Change::Cluster))]
#[case::bulk("POST", "/_bulk", Some(Change::Cluster))]
#[case::delete_by_query("POST", "/logs/_delete_by_query", Some(Change::Cluster))]
#[case::reindex("POST", "/_reindex", Some(Change::Cluster))]
#[case::a_template("PUT", "/_index_template/t", Some(Change::Cluster))]
#[case::a_data_stream("PUT", "/_data_stream/s", Some(Change::Cluster))]
#[case::a_data_stream_change("POST", "/_data_stream/_modify", Some(Change::Cluster))]
#[case::a_data_stream_delete("DELETE", "/_data_stream/s*", Some(Change::Cluster))]
#[case::a_pipeline("DELETE", "/_ingest/pipeline/p", Some(Change::Cluster))]
#[case::a_policy("PUT", "/_plugins/_ism/policies/p", Some(Change::Cluster))]
#[case::another_policy("POST", "/_plugins/_ism/change_policy/logs", Some(Change::Cluster))]
#[case::a_simulation("POST", "/_plugins/_ism/simulate", None)]
#[case::a_retry("POST", "/_plugins/_ism/retry/logs", Some(Change::Cluster))]
#[case::a_repository("PUT", "/_snapshot/r", Some(Change::Cluster))]
#[case::a_restore("POST", "/_snapshot/r/s/_restore", Some(Change::Cluster))]
#[case::aliases("POST", "/_aliases", Some(Change::Cluster))]
#[case::index_settings("PUT", "/_all/_settings", Some(Change::Cluster))]
#[case::force_merge("POST", "/_forcemerge", Some(Change::Cluster))]
#[case::cluster_settings("PUT", "/_cluster/settings", Some(Change::Settings))]
#[case::create("PUT", "/logs", Some(Change::Creates("logs".to_owned())))]
#[case::delete("DELETE", "/a,b", Some(Change::Deletes("a,b".to_owned())))]
#[case::delete_all("DELETE", "/_all", Some(Change::Deletes("*".to_owned())))]
#[case::delete_all_escaped("DELETE", "/%5Fall", Some(Change::Deletes("*".to_owned())))]
#[case::delete_by_escaped_wildcard("DELETE", "/%2A", Some(Change::Deletes("*".to_owned())))]
#[case::close("POST", "/logs/_close", Some(indices("logs")))]
#[case::close_all("POST", "/_all/_close", Some(indices("*")))]
#[case::open("POST", "/logs/_open", Some(indices("logs")))]
#[case::mapping("PUT", "/logs/_mapping", Some(indices("logs")))]
#[case::an_alias("PUT", "/logs/_alias/a", Some(indices("logs")))]
#[case::an_alias_removed("DELETE", "/logs/_aliases/a", Some(indices("logs")))]
#[case::an_alias_by_its_body("PUT", "/_alias", Some(Change::Cluster))]
#[case::an_alias_by_its_name("POST", "/_aliases/a", Some(Change::Cluster))]
#[case::rollover("POST", "/logs/_rollover", Some(indices("logs")))]
#[case::a_search("POST", "/logs/_search", None)]
#[case::multi_search("POST", "/_msearch", None)]
#[case::a_refresh("POST", "/logs/_refresh", None)]
#[case::a_flush("POST", "/_flush", None)]
#[case::cache_clear("POST", "/_cache/clear", None)]
#[case::a_snapshot("PUT", "/_snapshot/r/s", None)]
#[case::a_snapshot_delete("DELETE", "/_snapshot/r/s", None)]
#[case::a_user("PUT", "/_plugins/_security/api/internalusers/u", None)]
#[case::a_cancelled_task("POST", "/_tasks/n:1/_cancel", None)]
#[case::a_read("GET", "/logs", None)]
#[case::data_streams_read("GET", "/_data_stream", None)]
fn a_request_changes(#[case] method: &str, #[case] path: &str, #[case] change: Option<Change>) {
    let method = Method::from_bytes(method.as_bytes()).unwrap();
    assert_eq!(Change::of(&method, path), change);
}

#[rstest]
#[case::read_only(
    true,
    false,
    false,
    Some("blocked by: [FORBIDDEN/6/cluster read-only (api)];")
)]
#[case::allow_delete(
    false,
    true,
    false,
    Some("blocked by: [FORBIDDEN/13/cluster read-only / allow delete (api)];")
)]
#[case::allow_delete_on_a_delete(false, true, true, None)]
#[case::both(
    true,
    true,
    false,
    Some(
        "blocked by: [FORBIDDEN/6/cluster read-only (api), FORBIDDEN/13/cluster read-only / allow delete (api)];"
    )
)]
#[case::both_on_a_delete(
    true,
    true,
    true,
    Some("blocked by: [FORBIDDEN/6/cluster read-only (api)];")
)]
fn blocks_say_what_refuses_a_change(
    #[case] read_only: bool,
    #[case] allow_delete: bool,
    #[case] deletes_index: bool,
    #[case] expected: Option<&str>,
) {
    let guards = Guards {
        read_only,
        allow_delete,
        ..Guards::default()
    };
    assert_eq!(guards.blocks(deletes_index).as_deref(), expected);
}

#[rstest]
#[case::removed(r#"{"persistent":{"cluster.blocks.read_only":null}}"#, true)]
#[case::nested(
    r#"{"transient":{"cluster":{"blocks":{"read_only_allow_delete":false}}}}"#,
    true
)]
#[case::with_another(
    r#"{"persistent":{"cluster.blocks.read_only":null,"search.max_buckets":1}}"#,
    false
)]
#[case::both(
    r#"{"persistent":{"cluster.blocks.read_only":null},"transient":{"cluster.blocks.read_only":null}}"#,
    false
)]
#[case::another(r#"{"persistent":{"search.max_buckets":1}}"#, false)]
#[case::nothing("{}", false)]
#[case::not_json("{", true)]
fn only_a_change_of_one_block_alone_passes_a_block(#[case] body: &str, #[case] passes: bool) {
    assert_eq!(lifts_a_block(body.as_bytes()), passes);
}
