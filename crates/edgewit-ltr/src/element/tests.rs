use rstest::rstest;

use super::*;

fn reasons(refusal: Refusal) -> Vec<(&'static str, String)> {
    let mut all = Vec::new();
    let mut next = Some(refusal);
    while let Some(refusal) = next {
        all.push((refusal.kind, refusal.reason));
        next = refusal.cause.map(|cause| *cause);
    }
    all
}

/// An element of each type, as OpenSearch keeps it.
#[rstest]
#[case::a_feature(json!({"name": "e", "type": "feature", "feature": {
    "name": "e", "params": ["k"], "template_language": "mustache", "template": {"match_all": {}}
}}))]
#[case::a_set(json!({"name": "e", "type": "featureset", "featureset": {"name": "e", "features": [
    {"name": "a", "params": [], "template_language": "derived_expression", "template": "1"}
]}}))]
#[case::a_model(json!({"name": "e", "type": "model", "model": {
    "name": "e",
    "feature_set": {"name": "s", "features": []},
    "model": {"type": "model/linear", "definition": {}, "feature_normalizers": {}}
}}))]
fn an_element_is_read_as_it_was_kept(#[case] source: Value) {
    let kind = source["type"].as_str().expect("a type").to_owned();
    let element = Element::stored(&source, &kind).expect("an element");
    assert_eq!((element.kind(), element.name()), (kind.as_str(), "e"));
    assert_eq!(element.source(), source);
    assert_eq!(element.check(), Ok(()));
    let body = json!({&kind: source[&kind]});
    assert_eq!(Element::parse(&body, "e"), Ok((element, None)));
    assert_eq!(id(&kind, "e"), format!("{kind}-e"));
}

#[test]
fn a_store_without_the_type_has_no_element() {
    let refusal = Element::stored(&json!({"feature": {}}), "model").expect_err("a refusal");
    assert_eq!(refusal.reason, "No StorableElement found.");
}

#[rstest]
#[case::nothing(json!({}), &[("parsing_exception", "Element of type [feature,featureset,model] is mandatory.")])]
#[case::another_type(json!({"foo": {}}), &[("x_content_parse_exception", "[storable_elements] unknown field [foo]")])]
#[case::two(
    json!({"feature": {"template": "x"}, "featureset": {}}),
    &[("illegal_argument_exception", "[featureset] already set, only one element can be set at a time (feature,featureset,model).")]
)]
#[case::one_that_misses_a_field(json!({"feature": {}}), &[
    ("x_content_parse_exception", "[storable_elements] failed to parse field [feature]"),
    ("parsing_exception", "Field [template] is mandatory"),
])]
#[case::one_with_another_field(json!({"feature": {"foo": 1, "template": "x"}}), &[
    ("x_content_parse_exception", "[storable_elements] failed to parse field [feature]"),
    ("parsing_exception", "[feature] unknown field [foo]"),
    ("x_content_parse_exception", "[feature] unknown field [foo]"),
])]
#[case::no_way_to_try_it(json!({"feature": {"template": "x"}, "validation": {"index": "i"}}), &[
    ("x_content_parse_exception", "[storable_elements] failed to parse field [validation]"),
    ("illegal_argument_exception", "Required [params]"),
])]
#[case::nothing_to_try_it_with(json!({"feature": {"template": "x"}, "validation": {"params": {}}}), &[
    ("x_content_parse_exception", "[storable_elements] failed to parse field [validation]"),
    ("illegal_argument_exception", "Required [index]"),
])]
fn what_is_no_element_is_refused(#[case] body: Value, #[case] expected: &[(&'static str, &str)]) {
    let found = reasons(Element::parse(&body, "e").expect_err("a refusal"));
    let expected: Vec<_> = expected
        .iter()
        .map(|(kind, reason)| (*kind, (*reason).to_owned()))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn an_element_that_cannot_rank_does_not_pass() {
    let kept = json!({"model": {
        "name": "e", "feature_set": {"name": "s", "features": []}, "model": {"type": "zz", "definition": {}}
    }});
    let element = Element::stored(&kept, "model").expect("a model");
    assert_eq!(
        reasons(element.check().expect_err("a refusal")),
        [
            (
                "illegal_argument_exception",
                "Error while parsing model [e] with type [zz]".to_owned()
            ),
            (
                "illegal_argument_exception",
                "Unsupported LtrRanker format/type [zz]".to_owned()
            ),
        ]
    );
}
