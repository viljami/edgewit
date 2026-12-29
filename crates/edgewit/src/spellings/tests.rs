use axum::http::{Method, Uri};
use rstest::rstest;

use super::{placed, spelled};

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

#[rstest]
#[case::a_search("GET /_search?index=a", Some("/a/_search"))]
#[case::among_others(
    "GET /_search?size=1&index=a,b*&pretty",
    Some("/a,b*/_search?size=1&pretty")
)]
#[case::the_last_counts("GET /_count?index=a&index=b", Some("/b/_count"))]
#[case::none_is_every("GET /_count?index=", Some("/_count"))]
#[case::in_a_cat("GET /_cat/shards?h=index&index=a", Some("/_cat/shards/a?h=index"))]
#[case::the_health("GET /_cluster/health?index=a", Some("/_cluster/health/a"))]
#[case::a_part_of_the_statistics("GET /_stats/docs?index=a", Some("/a/_stats/docs"))]
#[case::a_field("GET /_mapping/field/x?index=a", Some("/a/_mapping/field/x"))]
#[case::the_path_counts("GET /a/_search?index=b&size=1", Some("/a/_search?size=1"))]
#[case::the_path_of_a_cat_counts("GET /_cat/recovery/a?index=b", Some("/_cat/recovery/a"))]
#[case::another_way_to_write_it("GET /_search?index=a+b/c", Some("/a%20b%2Fc/_search"))]
#[case::a_state(
    "GET /_cluster/state?indices=a&local=true",
    Some("/_cluster/state/_all/a?local=true")
)]
#[case::a_part_of_a_state(
    "GET /_cluster/state/metadata?indices=a",
    Some("/_cluster/state/metadata/a")
)]
#[case::a_state_has_no_index("GET /_cluster/state?index=a", None)]
#[case::a_mapping_is_changed_by_path("PUT /_mapping?index=a", None)]
#[case::no_indices("GET /_cat/aliases?index=a", None)]
#[case::nothing_named("GET /_search?indexes=a", None)]
fn indices_may_stand_in_a_parameter(#[case] given: &str, #[case] expected: Option<&str>) {
    let (method, uri) = given.split_once(' ').unwrap();
    let method = Method::from_bytes(method.as_bytes()).unwrap();

    let found = placed(&method, &uri.parse::<Uri>().unwrap());

    assert_eq!(found.map(|uri| uri.to_string()).as_deref(), expected);
}
