//! Which permission each endpoint needs.

use rstest::rstest;

use super::{Access, Body, Required, UNCLASSIFIED, classify, percent_decode};

fn cluster(actions: &[&'static str]) -> Access {
    Access::Check(Required {
        cluster: actions.to_vec(),
        ..Required::default()
    })
}

fn index(action: &'static str, expression: &str, creates: bool) -> Access {
    Access::Check(Required {
        indices: vec![(action, expression.to_owned())],
        creates,
        ..Required::default()
    })
}

#[rstest]
#[case::root("GET", "/", Access::Open)]
#[case::health("GET", "/_cluster/health", Access::Open)]
#[case::head_root("HEAD", "/", cluster(&["cluster:monitor/main"]))]
#[case::search(
    "POST",
    "/logs-*/_search",
    index("indices:data/read/search", "logs-*", false)
)]
#[case::count(
    "GET",
    "/logs/_count",
    index("indices:data/read/search", "logs", false)
)]
#[case::get_doc("GET", "/logs/_doc/1", index("indices:data/read/get", "logs", false))]
#[case::index_doc("PUT", "/logs/_doc/1", index("indices:data/write/index", "logs", true))]
#[case::auto_id("POST", "/logs/_doc", index("indices:data/write/index", "logs", true))]
#[case::delete_doc(
    "DELETE",
    "/logs/_doc/1",
    index("indices:data/write/delete", "logs", false)
)]
#[case::update(
    "POST",
    "/logs/_update/1",
    index("indices:data/write/update", "logs", true)
)]
#[case::create_index("PUT", "/logs", index("indices:admin/create", "logs", false))]
#[case::delete_index("DELETE", "/logs", index("indices:admin/delete", "logs", false))]
#[case::get_index("GET", "/logs", index("indices:admin/get", "logs", false))]
#[case::put_mapping(
    "PUT",
    "/logs/_mapping",
    index("indices:admin/mapping/put", "logs", false)
)]
#[case::get_mapping("GET", "/_mapping", index("indices:admin/mappings/get", "*", false))]
#[case::cat_indices("GET", "/_cat/indices", index("indices:monitor/stats", "*", false))]
#[case::cat_health("GET", "/_cat/health", cluster(&["cluster:monitor/health"]))]
#[case::cluster_settings("PUT", "/_cluster/settings", cluster(&["cluster:admin/settings/update"]))]
#[case::nodes_stats("GET", "/_nodes/n1/stats/jvm", cluster(&["cluster:monitor/nodes/stats"]))]
#[case::template("PUT", "/_index_template/t", cluster(&["indices:admin/index_template/put"]))]
#[case::snapshot("PUT", "/_snapshot/repo/snap", cluster(&["cluster:admin/snapshot/create"]))]
#[case::ism_policy("PUT", "/_plugins/_ism/policies/p", cluster(&["cluster:admin/opendistro/ism/policy/write"]))]
#[case::rollup_start("POST", "/_plugins/_rollup/jobs/r/_start", cluster(&["cluster:admin/opendistro/rollup/start"]))]
#[case::edgewit_docs("GET", "/_edgewit/docs", cluster(&["cluster:monitor/main"]))]
#[case::decoded_name(
    "GET",
    "/logs%2A/_search",
    index("indices:data/read/search", "logs*", false)
)]
fn endpoints_need_opensearchs_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] expected: Access,
) {
    assert_eq!(classify(method, path), expected);
}

#[test]
fn changing_an_alias_needs_the_permission_on_index_and_alias() {
    assert_eq!(
        classify("PUT", "/logs-1/_alias/logs"),
        Access::Check(Required {
            indices: vec![
                ("indices:admin/aliases", "logs-1".to_owned()),
                ("indices:admin/aliases", "logs".to_owned()),
            ],
            ..Required::default()
        })
    );
}

#[rstest]
#[case::bulk("POST", "/_bulk", &["indices:data/write/bulk"], Body::Bulk { default_index: None })]
#[case::index_bulk("PUT", "/logs/_bulk", &["indices:data/write/bulk"], Body::Bulk { default_index: Some("logs".to_owned()) })]
#[case::mget("GET", "/logs/_mget", &["indices:data/read/mget"], Body::Mget { default_index: Some("logs".to_owned()) })]
#[case::msearch("POST", "/_msearch", &["indices:data/read/msearch"], Body::Msearch { default_index: None })]
#[case::reindex("POST", "/_reindex", &["indices:data/write/reindex"], Body::Reindex)]
#[case::aliases("POST", "/_aliases", &[], Body::Aliases)]
fn requests_that_name_indices_in_their_body_are_checked_item_by_item(
    #[case] method: &str,
    #[case] path: &str,
    #[case] cluster: &[&'static str],
    #[case] body: Body,
) {
    assert_eq!(
        classify(method, path),
        Access::Check(Required {
            cluster: cluster.to_vec(),
            body: Some(body),
            ..Required::default()
        })
    );
}

#[rstest]
#[case::plugins("/_plugins/_security/api/internalusers/kirk", &["api", "internalusers", "kirk"])]
#[case::legacy("/_opendistro/_security/authinfo", &["authinfo"])]
fn security_endpoints_go_to_the_security_layer(#[case] path: &str, #[case] rest: &[&str]) {
    assert_eq!(
        classify("GET", path),
        Access::SecurityApi(rest.iter().map(|&part| part.to_owned()).collect())
    );
}

#[rstest]
#[case::unknown_system("GET", "/_tasks")]
#[case::unknown_endpoint("GET", "/logs/_termvectors")]
#[case::trailing_slash("GET", "/logs/_search/")]
#[case::unknown_cat("GET", "/_cat/recovery")]
fn an_endpoint_missing_from_the_table_is_closed(#[case] method: &str, #[case] path: &str) {
    assert_eq!(classify(method, path), cluster(&[UNCLASSIFIED]));
}

#[rstest]
#[case::plain("logs", "logs")]
#[case::star("logs%2A", "logs*")]
#[case::comma("a%2Cb", "a,b")]
#[case::bad_escape("50%", "50%")]
#[case::bad_hex("%zz", "%zz")]
fn path_segments_are_percent_decoded(#[case] segment: &str, #[case] decoded: &str) {
    assert_eq!(percent_decode(segment), decoded);
}
