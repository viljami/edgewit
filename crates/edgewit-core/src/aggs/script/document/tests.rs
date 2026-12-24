use rstest::rstest;
use serde_json::json;

use super::*;
use crate::json_tree;

fn script(source: &str) -> Result<DocScript, IndexError> {
    let body = json!({"source": source, "params": {"k": 3}}).to_string();
    let node = json_tree::parse(&body).unwrap();
    DocScript::parse("terms_set", &node, ("num_terms", Val::Int(4)))
}

#[rstest]
#[case::first("doc['n'].value", Val::Int(5))]
#[case::by_a_path("doc.n.value", Val::Int(5))]
#[case::of_two("doc['m'].value + doc['m'].size()", Val::Int(4))]
#[case::by_place("doc['m'][1]", Val::Int(7))]
#[case::given("Math.min(params.num_terms, params.k)", Val::Int(3))]
#[case::none("doc['none'].size() == 0 ? 1 : 2", Val::Int(1))]
#[case::empty("doc['none'].isEmpty() ? 1 : 2", Val::Int(1))]
#[case::a_field("doc.containsKey('n') && !doc.containsKey('x') ? 1 : 2", Val::Int(1))]
fn a_script_reads_the_values_of_a_document(#[case] source: &str, #[case] expected: Val) {
    let doc = json!({"n": [5], "m": [2, 7], "none": []});
    assert_eq!(script(source).unwrap().run(&doc).ok(), Some(expected));
}

#[test]
fn a_script_stops_at_a_value_that_is_missing() {
    let script = script("doc['none'].value").unwrap();
    assert!(script.run(&json!({"none": []})).is_err());
}

#[test]
fn a_script_knows_its_fields() {
    let source = "if (doc.containsKey('c') && doc.containsKey('a')) { return doc['b'].value } \
        return Math.max(-doc['b'].value, doc['a'].size())";
    let script = script(source).unwrap();
    assert_eq!(script.fields, ["a", "b"]);
    assert_eq!(script.asked, ["c"]);
}

#[rstest]
#[case::another_method("doc['n'].getValue()")]
#[case::the_list("doc['n']")]
#[case::of_the_value("doc['n'].value.length()")]
#[case::everything("doc")]
#[case::source("params._source.n")]
fn anything_else_is_refused(#[case] source: &str) {
    assert!(script(source).is_err(), "{source}");
}
