use rstest::rstest;
use serde_json::{Value, json};

use super::Relation;
use crate::mapping::Mappings;

#[rstest]
#[case::name(json!("a"), Some(("a", None)))]
#[case::object(json!({"name": "a", "parent": "1"}), Some(("a", Some("1"))))]
#[case::whole_number(json!({"name": "a", "parent": 7}), Some(("a", Some("7"))))]
#[case::fraction(json!({"name": "a", "parent": 1e7}), Some(("a", Some("1.0E7"))))]
#[case::last_of_several(json!({"name": ["b", "a"], "parent": ["1", ["2"], null]}), Some(("a", Some("2"))))]
#[case::no_name(json!({"parent": "1"}), None)]
#[case::no_text(json!(5), None)]
#[case::null(json!({"name": null}), None)]
fn a_value_names_a_relation(#[case] value: Value, #[case] expected: Option<(&str, Option<&str>)>) {
    let expected = expected.map(|(name, parent)| Relation {
        name: name.to_owned(),
        parent: parent.map(str::to_owned),
    });
    assert_eq!(Relation::of(&value), expected);
}

#[rstest]
#[case::parent(json!("q"), &[("j#q", "me")])]
#[case::child_and_parent(json!({"name": "a", "parent": "1"}), &[("j#q", "1"), ("j#a", "me")])]
#[case::child(json!({"name": "v", "parent": "2"}), &[("j#a", "2")])]
#[case::child_without_a_parent(json!("v"), &[])]
#[case::unknown(json!({"name": "x", "parent": "2"}), &[])]
fn a_document_has_its_id_and_that_of_its_parent(
    #[case] value: Value,
    #[case] expected: &[(&str, &str)],
) {
    let mappings =
        json!({"properties": {"j": {"type": "join", "relations": {"q": "a", "a": "v"}}}});
    let mappings = Mappings::parse(&mappings).unwrap();
    let join = mappings.join().unwrap();

    let ids = Relation::of(&value).unwrap().ids(&join, "me");

    let ids: Vec<_> = ids.iter().map(|(at, id)| (&**at, &**id)).collect();
    assert_eq!(ids, expected);
}
