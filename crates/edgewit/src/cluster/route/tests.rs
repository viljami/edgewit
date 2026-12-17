use axum::http::Method;
use rstest::rstest;
use serde_json::json;

use super::{Kind, classify, percent_decode, sum_into};

fn document(index: &str, id: &str) -> Kind {
    Kind::Document {
        index: index.to_owned(),
        id: id.to_owned(),
    }
}

#[rstest]
#[case::create_index(Method::PUT, "/logs", Kind::Metadata)]
#[case::delete_index(Method::DELETE, "/logs", Kind::Metadata)]
#[case::put_mapping(Method::PUT, "/logs/_mapping", Kind::Metadata)]
#[case::put_settings(Method::PUT, "/logs/_settings", Kind::Metadata)]
#[case::put_alias(Method::PUT, "/logs/_alias/all", Kind::Metadata)]
#[case::aliases(Method::POST, "/_aliases", Kind::Metadata)]
#[case::template(Method::PUT, "/_index_template/t", Kind::Metadata)]
#[case::cluster_settings(Method::PUT, "/_cluster/settings", Kind::Metadata)]
#[case::rollover(Method::POST, "/logs/_rollover", Kind::Metadata)]
#[case::get_index(Method::GET, "/logs", Kind::Local)]
#[case::get_mapping(Method::GET, "/logs/_mapping", Kind::Local)]
#[case::get_template(Method::GET, "/_index_template/t", Kind::Local)]
#[case::health(Method::GET, "/_cluster/health", Kind::Local)]
#[case::put_doc(Method::PUT, "/logs/_doc/1", document("logs", "1"))]
#[case::get_doc(Method::GET, "/logs/_doc/a%2Fb", document("logs", "a%2Fb"))]
#[case::create_doc(Method::PUT, "/logs/_create/1", document("logs", "1"))]
#[case::update_doc(Method::POST, "/logs/_update/1", document("logs", "1"))]
#[case::auto_id(Method::POST, "/logs/_doc", Kind::AutoId { index: "logs".to_owned() })]
#[case::bulk(Method::POST, "/_bulk", Kind::Bulk)]
#[case::index_bulk(Method::POST, "/logs/_bulk", Kind::Bulk)]
#[case::search(Method::POST, "/logs/_search", Kind::Search)]
#[case::count(Method::GET, "/_count", Kind::Search)]
#[case::msearch(Method::POST, "/_msearch", Kind::Search)]
#[case::refresh(Method::POST, "/logs/_refresh", Kind::Broadcast)]
#[case::refresh_all(Method::POST, "/_refresh", Kind::Broadcast)]
#[case::delete_by_query(Method::POST, "/logs/_delete_by_query", Kind::Broadcast)]
fn requests_are_routed_by_what_they_touch(
    #[case] method: Method,
    #[case] path: &str,
    #[case] expected: Kind,
) {
    assert_eq!(classify(&method, path), expected);
}

#[rstest]
#[case::ism(Method::PUT, "/_plugins/_ism/policies/p")]
#[case::rollup(Method::PUT, "/_plugins/_rollup/jobs/j")]
#[case::mget(Method::POST, "/_mget")]
#[case::index_mget(Method::GET, "/logs/_mget")]
fn apis_without_cluster_support_are_refused(#[case] method: Method, #[case] path: &str) {
    assert!(matches!(classify(&method, path), Kind::Unsupported(_)));
}

#[rstest]
#[case::plain("abc", "abc")]
#[case::slash("a%2Fb", "a/b")]
#[case::utf8("%C3%A4", "ä")]
#[case::invalid_escape("100%", "100%")]
#[case::bad_hex("%zz", "%zz")]
fn percent_escapes_are_decoded(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(percent_decode(text), expected);
}

#[test]
fn delete_by_query_answers_add_up() {
    let mut into = json!({
        "took": 5, "timed_out": false, "deleted": 2, "total": 3, "failures": [1],
        "batches": 1, "version_conflicts": 0
    });

    sum_into(
        &mut into,
        json!({
            "took": 9, "timed_out": true, "deleted": 4, "total": 4, "failures": [2],
            "batches": 1, "version_conflicts": 1
        }),
    );

    assert_eq!(
        into,
        json!({
            "took": 9, "timed_out": true, "deleted": 6, "total": 7, "failures": [1, 2],
            "batches": 2, "version_conflicts": 1
        })
    );
}
