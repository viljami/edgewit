use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{super::Mappings, Shown};

fn shown(body: &Value) -> Shown {
    Shown::parse(body).unwrap()
}

fn rendered(shown: &Shown) -> Value {
    let mut out = Map::new();
    shown.render(&mut out);
    out.into()
}

#[rstest]
#[case::nothing(json!({}), json!({}))]
#[case::empty_list(json!({"excludes": []}), json!({}))]
#[case::on(json!({"enabled": true}), json!({}))]
#[case::off_as_text(json!({"enabled": "false"}), json!({"_source": {"enabled": false}}))]
#[case::both_lists(
    json!({"includes": ["a"], "excludes": ["a.b"], "enabled": true}),
    json!({"_source": {"includes": ["a"], "excludes": ["a.b"]}})
)]
#[case::a_number(json!({"excludes": [1, "b"]}), json!({"_source": {"excludes": ["1", "b"]}}))]
fn a_mapping_shows_only_what_is_not_the_default(#[case] body: Value, #[case] expected: Value) {
    let shown = shown(&body);
    assert_eq!(rendered(&shown), expected);
    assert_eq!(shown.is_whole(), expected == json!({}));
}

#[rstest]
#[case::flag(json!(true), "[_parent] must be an object containing [type]")]
#[case::null(json!({"enabled": null}), "[enabled] on mapper [_source] of type [null] must not have a [null] value")]
#[case::unknown(json!({"foo": 1}), "unknown parameter [foo] on mapper [_source] of type [null]")]
#[case::no_flag(json!({"enabled": "x"}), "Failed to parse value [x] as only [true] or [false] are allowed.")]
#[case::no_list(json!({"excludes": "a"}), "[_source] takes [includes] and [excludes] as lists")]
#[case::recovery(
    json!({"recovery_source_enabled": false}),
    "Edgewit does not support [recovery_source_enabled] of [_source]: it always keeps the whole document for recovery"
)]
fn a_value_it_cannot_use_is_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(Shown::parse(&body).unwrap_err().reason, reason);
}

#[test]
fn an_index_takes_a_first_source_and_then_the_same_only() {
    let mut index = Shown::default();
    index.merge(None).unwrap();
    assert!(index.is_whole());
    let first = shown(&json!({"excludes": ["a", "o.x*"]}));
    index.merge(Some(&first)).unwrap();
    index.merge(Some(&first)).unwrap();
    index.merge(None).unwrap();
    assert_eq!(index, first);

    let other = shown(&json!({"enabled": false, "includes": ["c"]}));
    let refused = index.merge(Some(&other)).unwrap_err();
    assert_eq!(
        refused.reason,
        "Mapper for [_source] conflicts with existing mapper:\
         \n\tCannot update parameter [enabled] from [true] to [false]\
         \n\tCannot update parameter [includes] from [[]] to [[c]]\
         \n\tCannot update parameter [excludes] from [[a, o.x*]] to [[]]"
    );
    assert_eq!(index, first);
}

#[rstest]
#[case::whole(json!({}), r#"{"a": 1, "o": {"x": 2}}"#)]
#[case::none(json!({"enabled": false, "excludes": ["a"]}), "")]
#[case::without_a(json!({"excludes": ["a"]}), r#"{"o":{"x":2}}"#)]
#[case::only_o(json!({"includes": ["o.*"]}), r#"{"o":{"x":2}}"#)]
fn requests_see_the_document_as_the_mapping_says(#[case] body: Value, #[case] expected: &str) {
    let document = r#"{"a": 1, "o": {"x": 2}}"#;
    assert_eq!(shown(&body).text(document), expected);
}

#[rstest]
#[case::whole(json!({}), json!({"a": 1, "s": "x", "o": {"s": "y", "b": 2}}))]
#[case::none(json!({"enabled": false}), json!({"s": "x", "o": {"s": "y"}}))]
#[case::without_both(json!({"excludes": ["*s"]}), json!({"a": 1, "s": "x", "o": {"s": "y", "b": 2}}))]
#[case::only_a(json!({"includes": ["a"]}), json!({"a": 1, "s": "x", "o": {"s": "y"}}))]
fn stored_fields_are_added_to_what_is_shown(#[case] body: Value, #[case] expected: Value) {
    let stored = json!({"type": "text", "store": true});
    let mappings = json!({"properties": {
        "s": stored, "o": {"properties": {"s": stored, "b": {"type": "long", "store": false}}},
    }});
    let mappings = Mappings::parse(&mappings).unwrap();
    let document = json!({"a": 1, "s": "x", "o": {"s": "y", "b": 2}});
    let document = document.as_object().unwrap().clone();
    let seen = shown(&body).with_stored(document, &mappings);
    assert_eq!(Value::Object(seen), expected);
}
