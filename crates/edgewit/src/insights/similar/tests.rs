use rstest::rstest;
use serde_json::json;

use super::type_of;

#[rstest]
#[case::plain("k", Some("keyword"))]
#[case::text_with_fields("t", Some("text"))]
#[case::sub_field("t.raw", Some("keyword"))]
#[case::missing_sub_field("t.zz", None)]
#[case::in_an_object("o.p", Some("long"))]
#[case::object("o", None)]
#[case::below_a_leaf("f.a.b", Some("flat_object"))]
#[case::unmapped("zz", None)]
fn a_field_has_the_type_of_its_mapping(#[case] field: &str, #[case] expected: Option<&str>) {
    let mappings = json!({"properties": {
        "k": {"type": "keyword"},
        "t": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
        "o": {"properties": {"p": {"type": "long"}}},
        "f": {"type": "flat_object"},
    }});
    assert_eq!(type_of(&mappings, field).as_deref(), expected);
}
