use axum::http::{Method, Uri};
use rstest::rstest;

use super::spelled;

#[rstest]
#[case::every_mapping("GET /_mappings?pretty", Some("GET /_mapping?pretty"))]
#[case::a_mapping("GET /a,b*/_mappings", Some("GET /a,b*/_mapping"))]
#[case::put("PUT /a/_mappings", Some("PUT /a/_mapping"))]
#[case::post("POST /a/_mapping", Some("PUT /a/_mapping"))]
#[case::post_the_other_name("POST /a/_mappings/", Some("PUT /a/_mapping"))]
#[case::fields_have_no_other_name("GET /a/_mappings/field/x", None)]
#[case::every_setting(
    "GET /_settings?flat_settings=true",
    Some("GET /_all/_settings?flat_settings=true")
)]
#[case::named_settings(
    "GET /_settings/index.number*",
    Some("GET /_all/_settings/index.number*")
)]
#[case::put_settings("PUT /_settings", Some("PUT /_all/_settings"))]
#[case::nothing_deletes_settings("DELETE /_settings", None)]
#[case::nothing_puts_a_named_setting("PUT /_settings/x", None)]
#[case::the_settings_of_an_index("GET /a/_settings", None)]
#[case::every_mapping_posted("POST /_mapping", None)]
#[case::hot_threads("GET /_nodes/hotthreads", Some("GET /_nodes/hot_threads"))]
#[case::hot_threads_of_nodes(
    "GET /_nodes/hotthreads/hotthreads?x=1",
    Some("GET /_nodes/hotthreads/hot_threads?x=1")
)]
#[case::hot_threads_of_the_cluster(
    "GET /_cluster/nodes/a/hotthreads",
    Some("GET /_cluster/nodes/a/hot_threads")
)]
#[case::hot_threads_are_read("POST /_nodes/hotthreads", None)]
#[case::another("GET /a/_search", None)]
fn a_request_has_one_name(#[case] given: &str, #[case] expected: Option<&str>) {
    let (method, uri) = given.split_once(' ').unwrap();
    let method = Method::from_bytes(method.as_bytes()).unwrap();
    let found = spelled(&method, &uri.parse::<Uri>().unwrap());
    let found = found.map(|(method, uri)| format!("{method} {uri}"));
    let same = |found: &String| *found != given;
    assert_eq!(found.filter(same).as_deref(), expected);
}
