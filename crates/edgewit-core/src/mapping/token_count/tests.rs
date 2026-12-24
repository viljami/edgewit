use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    fields,
    mapping::{FieldType, Mappings},
};

fn mapped(more: &Value) -> Mappings {
    let mut field = json!({"type": "token_count", "analyzer": "standard"});
    for (name, value) in more.as_object().unwrap() {
        field[name] = value.clone();
    }
    Mappings::parse(&json!({"properties": {"n": field}})).unwrap()
}

#[rstest]
#[case::words(json!("one two three"), Some(3))]
#[case::nothing(json!(""), Some(0))]
#[case::a_number(json!(1.5), Some(1))]
#[case::a_flag(json!(true), Some(1))]
#[case::an_object(json!({"a": 1}), None)]
fn words_are_counted(#[case] value: Value, #[case] expected: Option<i64>) {
    let counter = mapped(&json!({}))
        .counter(&FieldType::Integer, "n")
        .unwrap();
    assert_eq!(counter.count(&value), expected);
}

/// An `english` analyzer leaves out `the`, in the middle and at the end, and puts no two words at one position.
#[rstest]
#[case::with_gaps(true, 5)]
#[case::without(false, 2)]
fn words_left_out_count_unless_told_otherwise(#[case] gaps: bool, #[case] expected: i64) {
    let mappings = mapped(&json!({"analyzer": "english", "enable_position_increments": gaps}));
    let counter = mappings.counter(&FieldType::Integer, "n").unwrap();
    assert_eq!(counter.count(&json!("the fox the dog the")), Some(expected));
}

#[test]
fn other_fields_count_nothing() {
    let integer = Mappings::parse(&json!({"properties": {"n": {"type": "integer"}}})).unwrap();
    assert!(integer.counter(&FieldType::Integer, "n").is_none());
    assert!(
        mapped(&json!({}))
            .counter(&FieldType::Keyword, "n")
            .is_none()
    );
}

/// Queries, sorts and `_field_caps` see an `integer`.
#[test]
fn searches_see_an_integer() {
    let mappings = mapped(&json!({}));
    let field = fields::lookup(&mappings, "n").unwrap();
    assert_eq!(mappings.type_name("n", field), "integer");
}
