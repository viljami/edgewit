use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    fields,
    mapping::{FieldType, MappingUpdate, Mappings},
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
    assert_eq!(counter.count(&value), expected.map(Ok));
}

/// An `english` analyzer leaves out `the`, in the middle and at the end, and puts no two words at one position.
#[rstest]
#[case::with_gaps(true, 5)]
#[case::without(false, 2)]
fn words_left_out_count_unless_told_otherwise(#[case] gaps: bool, #[case] expected: i64) {
    let mappings = mapped(&json!({"analyzer": "english", "enable_position_increments": gaps}));
    let counter = mappings.counter(&FieldType::Integer, "n").unwrap();
    assert_eq!(
        counter.count(&json!("the fox the dog the")),
        Some(Ok(expected))
    );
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

fn refusal(more: &Value) -> String {
    let mut field = json!({"type": "token_count", "analyzer": "standard"});
    for (name, value) in more.as_object().unwrap() {
        field[name] = value.clone();
    }
    let parsed = Mappings::parse(&json!({"properties": {"n": field}}));
    parsed.unwrap_err().reason
}

#[rstest]
#[case::null_text(json!({"null_value": "3"}), json!({"null_value": 3}))]
#[case::no_null(json!({"null_value": null}), json!({}))]
#[case::gaps(json!({"enable_position_increments": false}), json!({"enable_position_increments": false}))]
#[case::gaps_by_default(json!({"enable_position_increments": true}), json!({}))]
#[case::forgotten(json!({"boost": 2, "similarity": "BM25"}), json!({}))]
#[case::copied(json!({"copy_to": "g", "meta": {"a": "b"}}), json!({"copy_to": ["g"], "meta": {"a": "b"}}))]
fn parameters_are_kept(#[case] given: Value, #[case] kept: Value) {
    let mut expected = json!({"type": "token_count", "analyzer": "standard"});
    for (name, value) in kept.as_object().unwrap() {
        expected[name] = value.clone();
    }
    assert_eq!(mapped(&given).render()["properties"]["n"], expected);
}

#[rstest]
#[case::null_analyzer(json!({"analyzer": null}), "must not have a [null] value")]
#[case::fraction(json!({"null_value": 1.5}), "1.5 is not an integer value")]
#[case::text(json!({"null_value": "x"}), "For input string: \"x\"")]
#[case::length(json!({"ignore_above": 3}), "ignore_above")]
fn other_parameters_are_refused(#[case] given: Value, #[case] reason: &str) {
    let refused = refusal(&given);
    assert!(refused.contains(reason), "{refused}");
}

#[test]
fn an_analyzer_must_exist() {
    let mut mappings = mapped(&json!({"analyzer": "nope"}));
    let error = mappings.bind(&Arc::default()).unwrap_err();
    assert_eq!(
        error.reason,
        "analyzer [nope] has not been configured in mappings"
    );
    mapped(&json!({})).bind(&Arc::default()).unwrap();
}

#[rstest]
#[case::the_same(false, None)]
#[case::other(
    true,
    Some("Cannot update parameter [enable_position_increments] from [false] to [true]")
)]
fn gaps_stay_as_they_are(#[case] gaps: bool, #[case] why: Option<&str>) {
    let mut mappings = mapped(&json!({"enable_position_increments": false}));
    let update = MappingUpdate::parse(&json!({"properties": {"n": {
        "type": "token_count", "analyzer": "standard", "enable_position_increments": gaps,
    }}}))
    .unwrap();
    let refused = mappings.merge(&update).err().map(|error| error.reason);
    match why {
        Some(why) => assert!(refused.unwrap().contains(why)),
        None => assert_eq!(refused, None),
    }
}

/// Inside, each is the other's plain type.
#[rstest]
#[case::count(
    json!({"type": "token_count", "analyzer": "standard"}), json!({"type": "integer"}), "from type [token_count] to [integer]"
)]
#[case::constant(
    json!({"type": "constant_keyword", "value": "a"}), json!({"type": "keyword"}), "from type [constant_keyword] to [keyword]"
)]
fn a_type_does_not_become_the_one_it_is_inside(
    #[case] field: Value,
    #[case] update: Value,
    #[case] reason: &str,
) {
    let mut mappings = Mappings::parse(&json!({"properties": {"n": field}})).unwrap();
    let update = MappingUpdate::parse(&json!({"properties": {"n": update}})).unwrap();
    let refused = mappings.merge(&update).unwrap_err().reason;
    assert!(refused.contains(reason), "{refused}");
}
