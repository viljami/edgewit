use rstest::rstest;
use serde_json::json;

use super::*;

/// The size of the values of `document`, and how much more the index gets of it.
fn counted(mapping: &Value, document: &Value) -> (usize, usize) {
    let mappings = Mappings::parse(&json!({ "properties": mapping })).unwrap();
    let mut count = Count {
        mappings: &mappings,
        copies: BTreeMap::new(),
        own: 0,
        more: 0,
    };
    count.object(&mappings.properties, "", document.as_object().unwrap());
    (count.own, count.more)
}

/// Each as many times the size of the document, which has one text of 72 bytes: 200 with its place.
#[rstest]
#[case::plain(json!({"a": {"type": "text"}}), 0)]
#[case::multi_fields(json!({"a": {"type": "text", "fields": {"k": {"type": "keyword"}, "l": {"type": "keyword"}}}}), 2)]
#[case::fields_of_fields(json!({"a": {"type": "keyword", "fields": {"t": {"type": "text", "fields": {"k": {"type": "keyword"}}}}}}), 2)]
#[case::copy(json!({"a": {"type": "keyword", "copy_to": ["b", "c"]}, "b": {"type": "text", "fields": {"k": {"type": "keyword"}}}, "c": {"type": "keyword"}}), 3)]
#[case::copy_to_a_new_field(json!({"a": {"type": "keyword", "copy_to": "new"}}), 2)]
#[case::pairs(json!({"a": {"type": "text", "index_phrases": true}}), 2)]
#[case::starts(json!({"a": {"type": "text", "index_prefixes": {}}}), 2)]
#[case::all_starts(json!({"a": {"type": "text", "index_prefixes": {"min_chars": 1, "max_chars": 19}}}), 10)]
#[case::some_starts(json!({"a": {"type": "text", "index_prefixes": {"min_chars": 3, "max_chars": 9}}}), 4)]
#[case::copy_with_pairs(json!({"a": {"type": "keyword", "copy_to": "b"}, "b": {"type": "text", "index_phrases": true}}), 3)]
#[case::typed(json!({"a": {"type": "search_as_you_type"}}), 26)]
#[case::another_field(json!({"b": {"type": "keyword", "copy_to": "c"}}), 0)]
fn a_value_is_counted_for_each_field_it_goes_to(#[case] mapping: Value, #[case] times: usize) {
    let is_mapped = mapping.get("a").is_some();
    let (own, more) = counted(&mapping, &json!({"a": "x".repeat(72)}));
    assert_eq!((own, more), (if is_mapped { 200 } else { 0 }, 200 * times));
}

#[rstest]
#[case::list(json!({"a": ["x", ["y", 1], null]}), 4 * VALUE + 2)]
#[case::object(json!({"o": {"b": "xy"}}), VALUE + 2)]
#[case::objects(json!({"o": [{"b": "xy"}, {"b": 1}]}), 2 * VALUE + 2)]
#[case::dotted(json!({"o.b": "xy"}), VALUE + 2)]
#[case::flat(json!({"f": {"key": {"k": "xy"}}}), VALUE + 6)]
#[case::unmapped(json!({"z": "xy"}), 0)]
fn every_value_is_counted(#[case] document: Value, #[case] size: usize) {
    let twice = json!({"type": "keyword", "fields": {"k": {"type": "keyword"}}});
    let mapping = json!({
        "a": twice, "o": {"properties": {"b": twice}}, "f": {"type": "flat_object"},
    });
    let is_flat = document.get("f").is_some();
    let (own, more) = counted(&mapping, &document);
    assert_eq!((own, more), (size, if is_flat { 0 } else { size }));
}

/// A document of 200,000 values in 900 more fields, which took all the memory of a node, is refused before it is copied.
#[test]
fn a_small_document_does_not_become_a_large_one() {
    let targets: Vec<String> = (0..900).map(|n| format!("c{n}")).collect();
    let mapping = json!({"a": {"type": "keyword", "copy_to": targets}});
    let mappings = Mappings::parse(&json!({ "properties": mapping })).unwrap();
    let document = |values: usize| json!({"a": vec!["x"; values]}).as_object().unwrap().clone();

    let error = check(&mappings, &document(200_000)).unwrap_err();
    assert_eq!(
        error.reason,
        "The copy_to, fields, index_phrases and index_prefixes of the mapping make 46440000000 bytes more of this \
         document. One of its size can have 136754432."
    );
    assert_eq!(check(&mappings, &document(100)), Ok(()));
}

/// A large document may have as many times its size.
#[test]
fn a_large_document_has_its_multi_fields() {
    let keyword = json!({"type": "keyword"});
    let sub = json!({"a": keyword, "b": keyword, "c": keyword, "d": keyword});
    let mapping = json!({"properties": {"a": {"type": "text", "fields": sub}}});
    let mappings = Mappings::parse(&mapping).unwrap();
    let document = json!({"a": "x".repeat(30 * 1024 * 1024)});
    assert_eq!(check(&mappings, document.as_object().unwrap()), Ok(()));
}

/// The most of any field, wherever it is.
#[rstest]
#[case::no_fields(json!({}), 0)]
#[case::once(json!({"a": {"type": "keyword"}}), 0)]
#[case::the_most(json!({"a": {"type": "keyword"}, "b": {"type": "text", "index_phrases": true}, "c": {"type": "keyword"}}), 2)]
#[case::in_an_object(json!({"o": {"properties": {"a": {"type": "keyword", "fields": {"k": {"type": "keyword"}}}}}}), 1)]
#[case::copied_from_an_object(json!({"o": {"properties": {"a": {"type": "keyword", "copy_to": ["b", "c", "d"]}}}}), 6)]
fn the_most_that_a_mapping_indexes_a_value(#[case] mapping: Value, #[case] expected: usize) {
    let mappings = Mappings::parse(&json!({ "properties": mapping })).unwrap();
    assert_eq!(most(&mappings), expected);
}

/// A document may be four times as large, so one that cannot be more is not counted.
#[rstest]
#[case(4, true)]
#[case(5, false)]
fn which_mappings_take_any_document(#[case] most: usize, #[case] expected: bool) {
    assert_eq!(takes_all(most), expected);
}
