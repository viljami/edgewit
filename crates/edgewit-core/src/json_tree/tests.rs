use serde_json::json;

use super::*;

#[test]
fn values_keep_their_positions() {
    let node = parse("{\"query\":{\"bogus\":{}},\n \"size\": -1.5e2}").unwrap();
    let fields = node.fields().unwrap();
    assert_eq!(fields[0].pos, Pos { line: 1, col: 2 });
    let inner = fields[0].value.fields().unwrap();
    assert_eq!(inner[0].value.pos, Pos { line: 1, col: 19 });
    assert_eq!(fields[1].pos, Pos { line: 2, col: 2 });
    assert_eq!(fields[1].value.pos, Pos { line: 2, col: 10 });
    assert_eq!(
        node.to_value(),
        json!({"query": {"bogus": {}}, "size": -150.0})
    );
}

#[test]
fn fields_keep_document_order_and_duplicates() {
    let node = parse_repeated(r#"{"b":1,"a":"x\"yé","b":[true,null]}"#).unwrap();
    let names: Vec<&str> = node
        .fields()
        .unwrap()
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(names, ["b", "a", "b"]);
    assert_eq!(node.fields().unwrap()[1].value.as_str(), Some("x\"yé"));
    assert_eq!(node.fields().unwrap()[2].value.token(), "START_ARRAY");
}

#[test]
fn columns_count_characters() {
    let node = parse(r#"{"é":1}"#).unwrap();
    assert_eq!(node.fields().unwrap()[0].value.pos, Pos { line: 1, col: 6 });
}

#[test]
fn syntax_errors_name_where_they_are() {
    assert_eq!(
        parse("{not json").unwrap_err(),
        "expected a field name at [1:2]"
    );
    assert!(parse("[1,]").is_err());
    assert!(parse("{} x").is_err());
    assert!(parse("\"open").is_err());
    assert!(parse(&"[".repeat(200)).is_err());
}

#[test]
fn a_name_that_an_object_has_twice_is_refused_where_it_is() {
    let text = "{\"a\": 1,\n \"b\": {\"a\": 2, \"c\": 3, \"a\": 4}}";
    let refused = parse(text).unwrap_err();
    assert!(
        refused.starts_with("Duplicate Object property \"a\""),
        "{refused}"
    );
    assert!(refused.contains("[2:"), "{refused}");
    assert!(parse(r#"{"a": {"a": 1}, "b": [{"a": 1}, {"a": 2}]}"#).is_ok());
}
