use rstest::rstest;
use serde_json::{Value, json};

use super::{METADATA, matching};

fn mappings() -> Value {
    json!({
        "_routing": {"required": true},
        "properties": {
            "title": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
            "empty": {"type": "object"},
            "none": {"type": "nested"},
            "user": {"properties": {"name": {"type": "keyword"}}},
            "lines": {"type": "nested", "properties": {"n": {"type": "long"}}}
        }
    })
}

#[rstest]
#[case::whole_name(&["title"], &["title"])]
#[case::sub_field(&["title.raw"], &["title.raw"])]
#[case::inside_an_object(&["user.name"], &["user.name"])]
#[case::inside_a_nested_object(&["lines.*"], &["lines.n"])]
#[case::objects_are_no_fields(&["user", "empty", "none", "lines"], &[])]
#[case::several_patterns(&["title*", "*name"], &["title", "title.raw", "user.name"])]
#[case::unknown(&["nope", "TITLE"], &[])]
#[case::all_is_no_field(&["_all"], &[])]
fn fields_match_by_their_full_name(#[case] patterns: &[&str], #[case] expected: &[&str]) {
    let found = matching(&mappings(), patterns, None);

    assert_eq!(found.keys().collect::<Vec<_>>(), expected);
}

#[test]
fn a_field_is_shown_under_the_last_part_of_its_name() {
    let found = matching(&mappings(), &["title.raw"], None);

    assert_eq!(
        Value::Object(found),
        json!({"title.raw": {"full_name": "title.raw", "mapping": {"raw": {"type": "keyword"}}}})
    );
}

#[test]
fn a_metadata_field_shows_what_the_index_sets_of_it() {
    let found = matching(&mappings(), &["_*"], None);

    assert_eq!(found.len(), METADATA.len());
    assert_eq!(
        found["_routing"],
        json!({"full_name": "_routing", "mapping": {"_routing": {"required": true}}})
    );
    assert_eq!(found["_id"], json!({"full_name": "_id", "mapping": {}}));
}

#[test]
fn an_index_without_a_mapping_has_no_fields() {
    assert!(matching(&json!({}), &["*"], None).is_empty());
}
