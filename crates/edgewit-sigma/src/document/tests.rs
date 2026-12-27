use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::plain("user", vec![json!("root")])]
#[case::object("process.name", vec![json!("cmd")])]
#[case::dotted_name("process.parent.id", vec![json!(7)])]
#[case::list("ports", vec![json!(22), json!(80), json!(81)])]
#[case::list_of_objects("files.name", vec![json!("a"), json!("b")])]
#[case::alias("login", vec![json!("root")])]
#[case::null("gone", vec![])]
#[case::missing("process.exe", vec![])]
#[case::object_itself("process", vec![])]
fn values(#[case] path: &str, #[case] expected: Vec<Value>) {
    let source = json!({
        "user": "root",
        "process": {"name": "cmd", "parent.id": 7},
        "ports": [22, [80, 81], null],
        "files": [{"name": "a"}, {"name": "b"}],
        "gone": null,
    });
    let aliases = HashMap::from([("login".to_owned(), "user".to_owned())]);
    let document = Document {
        source: &source,
        aliases: &aliases,
    };
    let found: Vec<Value> = document.values(path).into_iter().cloned().collect();
    assert_eq!(found, expected);
}

#[test]
fn all_values_are_those_of_every_field() {
    let source = json!({"a": {"b": [1, {"c": "x"}]}, "d": null, "e": true});
    let document = Document {
        source: &source,
        aliases: &HashMap::new(),
    };
    let found: Vec<Value> = document.all().into_iter().cloned().collect();
    assert_eq!(found, vec![json!(1), json!("x"), json!(true)]);
}
