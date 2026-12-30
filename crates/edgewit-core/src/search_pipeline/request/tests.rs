use std::collections::BTreeMap;

use rstest::rstest;

use super::*;

/// The size a search of `size` gets from `factor`, and what is kept for the answer.
fn oversampled(size: &Value, options: &Value) -> (Value, State) {
    let mut config = Config::new("oversample", None, options.as_object().unwrap().clone());
    let step = parse(&mut config, None).unwrap();
    let mut body = Map::new();
    if !size.is_null() {
        body.insert("size".to_owned(), size.clone());
    }
    let mut state = State::default();
    step.run(&mut body, &mut state).unwrap();
    (body["size"].clone(), state)
}

#[rstest]
#[case::whole(json!(4), json!(3), 12)]
#[case::rounded_up(json!(3), json!(1.1), 4)]
#[case::once(json!(3), json!(1), 3)]
#[case::text(json!(3), json!("2"), 6)]
#[case::the_default_size(json!(null), json!(2), 20)]
#[case::nothing(json!(0), json!(9), 0)]
#[case::the_largest(json!(2_147_483_647), json!(2), 2_147_483_647)]
fn a_search_asks_for_more(#[case] size: Value, #[case] factor: Value, #[case] expected: u64) {
    let (more, state) = oversampled(&size, &json!({"sample_factor": factor}));
    assert_eq!(more, json!(expected));
    let asked = size.as_u64().unwrap_or(10);
    assert_eq!(
        state.kept,
        BTreeMap::from([(
            "original_size".to_owned(),
            Carried::Int(i32::try_from(asked).unwrap())
        )])
    );
}

#[test]
fn the_size_is_kept_under_its_prefix() {
    let options = json!({"sample_factor": 2, "context_prefix": "p"});
    let (_, state) = oversampled(&json!(1), &options);
    assert_eq!(
        state.kept,
        BTreeMap::from([("p.original_size".to_owned(), Carried::Int(1))])
    );
}

/// As in OpenSearch, which has a processor of that name that does nothing.
#[test]
fn question_rewrite_changes_nothing() {
    let parsed = |options: Value| {
        let options = options.as_object().unwrap().clone();
        parse(&mut Config::new("question_rewrite", None, options), None)
    };
    let step = parsed(json!({"model_id": "m"})).unwrap();
    let mut body = json!({"size": 1}).as_object().unwrap().clone();
    let before = body.clone();
    step.run(&mut body, &mut State::default()).unwrap();
    assert_eq!(body, before);
    let refused = parsed(json!({})).unwrap_err();
    assert_eq!(refused.reason, "[model_id] required property is missing");
}
