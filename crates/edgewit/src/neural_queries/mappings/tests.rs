use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::index("PUT", "/t", Some("mappings"))]
#[case::more_fields("PUT", "/t/_mapping", Some(""))]
#[case::more_fields_by_post("POST", "/t/_mappings", Some(""))]
#[case::index_last("PUT", "/_mapping/t", Some(""))]
#[case::index_template("PUT", "/_index_template/t", Some("template.mappings"))]
#[case::component("POST", "/_component_template/t", Some("template.mappings"))]
#[case::old_template("PUT", "/_template/t", Some("mappings"))]
#[case::document("PUT", "/t/_doc/1", None)]
#[case::bulk("POST", "/_bulk", None)]
#[case::simulated("POST", "/_index_template/_simulate", None)]
#[case::read("GET", "/t/_mapping", None)]
#[case::search("POST", "/t", None)]
fn mappings_are_where_requests_have_them(
    #[case] method: &str,
    #[case] path: &str,
    #[case] expected: Option<&str>,
) {
    let method = Method::from_bytes(method.as_bytes()).unwrap();
    let found = place(&method, path).map(|place| place.join("."));
    assert_eq!(found.as_deref(), expected);
}

#[test]
fn the_mappings_are_found_in_a_body() {
    let mut body = json!({"template": {"mappings": {"a": 1}}});
    let found = within(&mut body, &["template", "mappings"]);
    assert_eq!(found.cloned(), Some(json!({"a": 1})));
    assert_eq!(within(&mut body, &["mappings"]), None);
}
