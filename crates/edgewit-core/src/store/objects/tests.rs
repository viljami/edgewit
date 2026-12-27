//! What a document's columns say of its objects.

use serde_json::{Value, json};

use rstest::rstest;
use tantivy::schema::OwnedValue;

use super::json_object;
use crate::{fields::indexed, mapping::Mappings};

/// The columns of `document`, with their marks shown as `#`.
fn columns(document: &Value) -> Value {
    let mappings = Mappings::parse(&json!({"properties": {
        "n": {"type": "long"},
        "c": {"type": "nested", "properties": {
            "p": {"type": "long"}, "x": {"type": "text"}, "r": {"type": "integer_range"},
            "in": {"type": "nested", "properties": {"v": {"type": "long"}}},
        }},
    }}));
    let values = indexed(&mappings.unwrap(), "1", &document.to_string());
    let Some(OwnedValue::Object(columns)) = json_object(&values) else {
        return Value::Null;
    };
    let shown = columns.into_iter().map(|(name, value)| {
        let value = match value {
            OwnedValue::I64(number) => json!(number),
            OwnedValue::Array(numbers) => numbers
                .iter()
                .map(|number| match number {
                    OwnedValue::I64(number) => json!(number),
                    other => panic!("{other:?}"),
                })
                .collect(),
            other => panic!("{other:?}"),
        };
        (name.replace('\u{1E}', "#"), value)
    });
    Value::Object(shown.collect())
}

#[rstest]
#[case::no_objects(json!({"n": 1}), json!({"c#o": 0, "c.in#o": 0}))]
#[case::one_value_each(json!({"c": [{"p": 1}, {"p": 2}]}), json!({"c#o": 2, "c.in#o": 0}))]
#[case::some_without(json!({"c": [{"p": 1}, {}, {"p": [2, 3]}, {}]}), json!({"c#o": 4, "c.in#o": 0, "c.p#v": [1, 0, 2, 0]}))]
#[case::last_without(json!({"c": [{"p": 1}, {}]}), json!({"c#o": 2, "c.in#o": 0, "c.p#v": [1, 0]}))]
#[case::deeper(json!({"c": [{"in": [{"v": 1}, {"v": 2}]}, {"p": 1, "in": {"v": [3, 4]}}]}),
    json!({"c#o": 2, "c.in#o": 3, "c.p#v": [0, 1], "c.in#v": [2, 1], "c.in.v#v": [1, 1, 2]}))]
#[case::one_inside_each(json!({"c": [{"in": {"v": 1}}, {"in": {"v": 1}}]}), json!({"c#o": 2, "c.in#o": 2, "c.in#v": [1, 1]}))]
#[case::none_in_the_last(json!({"c": [{"in": {}}, {}]}), json!({"c#o": 2, "c.in#o": 1, "c.in#v": [1, 0]}))]
#[case::inside_none(json!({"c": [{"in": {}}, {}], "c.in": {}}), json!({"c#o": 2, "c.in#o": 2, "c.in#v": [1, 0, 0]}))]
#[case::outside(json!({"c": [{"p": 1}], "c.p": 2}), json!({"c#o": 1, "c.in#o": 0, "c.p#v": [1, 0]}))]
#[case::nothing_but_outside(json!({"c.p": 2}), json!({"c#o": 0, "c.in#o": 0, "c.p#v": [0]}))]
#[case::other_columns(json!({"c": [{"x": "a"}, {"r": {"gte": 1}}]}), json!({"c#o": 2, "c.in#o": 0}))]
fn values_are_counted_by_object(#[case] document: Value, #[case] expected: Value) {
    assert_eq!(columns(&document), expected);
}

#[test]
fn an_index_without_nested_fields_counts_nothing() {
    let mappings = Mappings::parse(&json!({"properties": {"c": {"type": "object"}}})).unwrap();
    assert!(json_object(&indexed(&mappings, "1", r#"{"c": [{}]}"#)).is_none());
}
