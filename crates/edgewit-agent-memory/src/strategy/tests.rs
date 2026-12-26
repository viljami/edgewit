use rstest::rstest;
use serde_json::{Value, json};

use super::{Strategy, merge};
use crate::Words;

fn strategy(value: &Value) -> Strategy {
    Strategy::read(value).expect("a strategy")
}

fn kept() -> Vec<Strategy> {
    vec![strategy(&json!({
        "id": "sem", "enabled": true, "type": "semantic", "namespace": ["user"], "configuration": {"a": 1},
    }))]
}

fn changed(change: &Value) -> Result<Value, (u16, String)> {
    let mut kept = kept();
    let merged = merge(&mut kept, vec![strategy(change)], &|| "0a1b2c3d".to_owned());
    merged.map_err(|refusal| (refusal.status, refusal.reason))?;
    Ok(kept.iter().map(Strategy::show).collect())
}

#[rstest]
#[case::turned_off(&json!({"id": "sem", "enabled": false}), &json!([
    {"id": "sem", "enabled": false, "type": "SEMANTIC", "namespace": ["user"], "configuration": {"a": 1}},
]))]
#[case::for_others(&json!({"id": "sem", "namespace": ["team"], "configuration": {"b": 2}}), &json!([
    {"id": "sem", "enabled": true, "type": "SEMANTIC", "namespace": ["team"], "configuration": {"b": 2}},
]))]
#[case::a_new_one(&json!({"type": "USER_PREFERENCE", "namespace": ["user"]}), &json!([
    {"id": "sem", "enabled": true, "type": "SEMANTIC", "namespace": ["user"], "configuration": {"a": 1}},
    {"id": "user_preference_0a1b2c3d", "enabled": true, "type": "USER_PREFERENCE", "namespace": ["user"]},
]))]
fn a_change_goes_to_the_strategy_with_its_id(#[case] change: &Value, #[case] expected: &Value) {
    assert_eq!(changed(change).as_ref(), Ok(expected));
}

#[rstest]
#[case::unknown(&json!({"id": "zz"}), 404, "Strategy with id zz not found")]
#[case::another_type(
    &json!({"id": "sem", "type": "SUMMARY"}), 400,
    "Cannot change strategy type from SEMANTIC to SUMMARY for strategy sem"
)]
#[case::for_nobody(
    &json!({"id": "sem", "namespace": []}), 400,
    "Strategy namespace is required. Please provide a non-empty namespace array."
)]
#[case::new_without_a_type(&json!({"namespace": ["user"]}), 400, "Strategy type is required.")]
fn a_change_that_cannot_be(#[case] change: &Value, #[case] status: u16, #[case] reason: &str) {
    assert_eq!(changed(change), Err((status, reason.to_owned())));
}

#[test]
fn a_type_that_there_is_not() {
    let refused = Strategy::read(&json!({"type": "ZZ"})).expect_err("no strategy");
    let expected = "Invalid memory type: ZZ. Must be SEMANTIC, USER_PREFERENCE, or SUMMARY";
    assert_eq!(refused.reason, expected);
}

#[rstest]
#[case::all_there(&["user"], Some(&["user"][..]))]
#[case::one_missing(&["user", "team"], None)]
fn facts_belong_to_what_a_strategy_names(
    #[case] names: &[&str],
    #[case] expected: Option<&[&str]>,
) {
    let words = |names: &[&str]| -> Words {
        let words = names
            .iter()
            .map(|name| ((*name).to_owned(), "x".to_owned()));
        words.collect()
    };
    let strategy = strategy(&json!({"type": "SUMMARY", "namespace": names}));
    assert_eq!(
        strategy.space(&words(&["user", "session"])),
        expected.map(words)
    );
}

#[rstest]
#[case::a_text(json!("m"), Some("m"))]
#[case::a_number(json!(7), Some("7"))]
#[case::nothing(json!(null), None)]
#[case::blank(json!(" "), None)]
fn an_option_is_a_text(#[case] value: Value, #[case] expected: Option<&str>) {
    let strategy = strategy(&json!({"configuration": {"llm_id": value}}));
    assert_eq!(strategy.option("llm_id").as_deref(), expected);
}

#[rstest]
#[case::said(json!({"enabled": false}), false)]
#[case::not_said(json!({}), true)]
fn a_strategy_is_on_unless_it_says_otherwise(#[case] value: Value, #[case] expected: bool) {
    assert_eq!(strategy(&value).is_on(), expected);
}
