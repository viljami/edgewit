use rstest::rstest;
use serde_json::json;

use super::*;

const NOW: &str = "2026-12-27T18:12:10.332Z";
const GROUP: &str = "HgJvbMORTX-E__VRaYbEKw";

fn asked(body: &Value) -> Asked {
    Asked::read(body).expect("a body")
}

fn rule(mut body: Value) -> Rule {
    body[FEATURE] = json!(GROUP);
    Rule::new(asked(&body), NOW.to_owned()).expect("a rule")
}

/// The ids that OpenSearch gave these rules.
#[rstest]
#[case::of_indices(json!({"description": 1, "index_pattern": ["num"]}), "aec45c5d-3aef-3129-a944-23294339e984")]
#[case::of_users(
    json!({"description": "d", "principal": {"username": ["bob"]}}),
    "bb943a5b-aac7-3d22-8016-d94f528256eb"
)]
fn the_id_follows_from_what_the_rule_says(#[case] body: Value, #[case] id: &str) {
    assert_eq!(rule(body).id, id);
}

#[test]
fn a_rule_shows_what_was_asked() {
    let shown = rule(json!({
        "description": "d", "id": "mine", "updated_at": "x", "x": 5, "y": null,
        "index_pattern": ["logs*", "b", "b"],
        "principal": {"username": ["bob", "al"], "role": ["r|1"]},
    }))
    .shown();
    let id = shown["id"].clone();
    let expected = json!({
        "id": id, "description": "d", "index_pattern": ["b", "logs*"],
        "principal": {"role": ["r|1"], "username": ["al", "bob"]}, "workload_group": GROUP, "updated_at": NOW,
    });
    assert_eq!(shown, expected);
}

#[rstest]
#[case::no_object(json!([]), "Expected START_OBJECT token but found [null]")]
#[case::unknown_list(json!({"x": []}), "x is not a valid attribute within the workload_group feature.")]
#[case::unknown_object(json!({"x": {}}), "x is not a valid attribute within the workload_group feature.")]
#[case::group_in_a_list(
    json!({"workload_group": ["a"]}),
    "workload_group is not a valid attribute within the workload_group feature."
)]
#[case::object_of_indices(
    json!({"index_pattern": {}}),
    "Expected START_ARRAY token for index_pattern attribute but got START_OBJECT"
)]
#[case::list_of_users(
    json!({"principal": ["bob"]}),
    "Expected START_OBJECT token for principal attribute but got START_ARRAY"
)]
#[case::one_user(
    json!({"principal": {"username": "bob"}}),
    "Expected START_ARRAY token for principal attribute but got VALUE_STRING"
)]
#[case::unknown_part(json!({"principal": {"x": []}}), "Invalid field: x. Allowed fields are: role, username")]
#[case::number(json!({"index_pattern": [1]}), "Unexpected token in array: VALUE_NUMBER")]
#[case::nothing(json!({"index_pattern": [null]}), "Unexpected token in array: VALUE_NULL")]
#[case::boolean(json!({"index_pattern": [true]}), "Unexpected token in array: VALUE_BOOLEAN")]
fn a_body_of_another_shape_is_refused(#[case] body: Value, #[case] reason: &str) {
    let refused = Asked::read(&body).expect_err("a refusal");
    assert_eq!(refused.kind, ErrorKind::XContentParseException);
    assert_eq!(refused.reason, reason);
}

#[rstest]
#[case::nothing(json!({}))]
#[case::no_group(json!({"description": "d", "index_pattern": ["a"]}))]
#[case::no_description(json!({"workload_group": GROUP, "index_pattern": ["a"]}))]
fn a_rule_without_a_group_or_a_description_has_no_id(#[case] body: Value) {
    let refused = Rule::new(asked(&body), NOW.to_owned()).expect_err("a refusal");
    let expected = "Cannot compute ID: required fields are missing.";
    assert_eq!(
        (refused.kind, refused.reason.as_str()),
        (ErrorKind::IllegalStateException, expected)
    );
}

#[rstest]
#[case::nothing_to_look_at(json!({}), "1: Rule should have at least 1 attribute requirement;")]
#[case::a_pattern_as_text(
    json!({"index_pattern": "a"}),
    "1: Rule should have at least 1 attribute requirement;"
)]
#[case::no_values(json!({"index_pattern": []}), "1: Attribute values for index_pattern cannot be empty.;")]
#[case::everything(
    json!({"description": "", "workload_group": "", "index_pattern": ["a"]}),
    "1: Rule description can't be null or empty;2: Rule featureValue can't be null or empty;3:  is not a valid \
     workload group id.;"
)]
#[case::unknown_group(
    json!({"workload_group": "x", "index_pattern": ["a"]}),
    "1: x is not a valid workload group id.;"
)]
#[case::long_description(
    json!({"description": "é".repeat(257), "index_pattern": ["a"]}),
    "1: Rule description cannot exceed 256 characters.;"
)]
#[case::many_values(
    json!({"index_pattern": ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10"]}),
    "1: Each attribute can only have a maximum of 10 values. The input attribute index_pattern has length 11, which \
     exceeds this limit.;"
)]
#[case::values(
    json!({"index_pattern": ["", "a*b", "a**"]}),
    "1: Attribute value [] is invalid (empty or exceeds 100 characters);2: Attribute value [a**] is invalid (only one \
     '*' is allowed and it must appear at the end);3: Attribute value [a*b] is invalid (only one '*' is allowed and it \
     must appear at the end);"
)]
fn a_rule_that_cannot_be_is_refused(#[case] fields: Value, #[case] wrong: &str) {
    let mut body = json!({"description": "d", "workload_group": GROUP});
    for (key, value) in fields.as_object().expect("an object") {
        body[key] = value.clone();
    }
    let rule = Rule::new(asked(&body), NOW.to_owned()).expect("a rule");
    let refused = rule.check(|id| id == GROUP).expect_err("a refusal");
    let wrong = format!("Validation Failed: {wrong}");
    let reason = format!("org.opensearch.common.ValidationException: {wrong}");
    let cause = IndexError::of(ErrorKind::ValidationException, wrong);
    assert_eq!(
        refused,
        IndexError::illegal_argument(reason).with_caused_by(cause)
    );
}

#[rstest]
#[case::values(
    json!(["0", "1", "2", "3", "4", "5", "6", "7", "8", "é".repeat(100)]),
    "é".repeat(256)
)]
#[case::patterns(json!(["*", "a*"]), "d".to_owned())]
fn a_rule_at_the_limits_is_fine(#[case] values: Value, #[case] description: String) {
    let rule = rule(json!({"description": description, "index_pattern": values}));
    assert_eq!(rule.check(|id| id == GROUP), Ok(()));
}

#[test]
fn a_change_keeps_the_rest_and_the_id() {
    let before = rule(json!({"description": "d", "index_pattern": ["a"]}));
    let later = "later".to_owned();
    let same = before.changed(Asked::default(), later.clone());
    let expected = Rule {
        updated_at: later.clone(),
        ..before.clone()
    };
    assert_eq!(same, expected);

    let body = json!({"description": "e", "workload_group": "x", "principal": {"role": ["r"]}, "index_pattern": ["b"]});
    let after = before.changed(asked(&body), later);
    let mut shown = after.shown();
    shown["updated_at"] = Value::Null;
    let mut expected = body;
    expected["id"] = json!(before.id);
    expected["updated_at"] = Value::Null;
    assert_eq!(shown, expected);
}

#[rstest]
#[case::same_value(json!({"index_pattern": ["a", "b"]}), json!({"index_pattern": ["b", "c"]}), true)]
#[case::other_values(json!({"index_pattern": ["a*"]}), json!({"index_pattern": ["ab"]}), false)]
#[case::one_attribute_more(
    json!({"index_pattern": ["a"]}),
    json!({"index_pattern": ["a"], "principal": {"role": ["r"]}}),
    false
)]
#[case::other_users(
    json!({"index_pattern": ["a"], "principal": {"role": ["q"]}}),
    json!({"index_pattern": ["a"], "principal": {"role": ["r"]}}),
    false
)]
#[case::other_attribute(json!({"index_pattern": ["a"]}), json!({"principal": {"role": ["a"]}}), false)]
fn rules_overlap_when_each_attribute_shares_a_value(
    #[case] one: Value,
    #[case] other: Value,
    #[case] do_overlap: bool,
) {
    let with = |mut body: Value| {
        body["description"] = json!("d");
        rule(body)
    };
    let (one, other) = (with(one), with(other));
    assert_eq!(one.overlaps(&other), do_overlap);
    assert_eq!(other.overlaps(&one), do_overlap);
}
