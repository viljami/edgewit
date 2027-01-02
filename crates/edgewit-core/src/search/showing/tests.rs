use serde_json::{Value, json};

use super::{Query, dsl, parse};
use crate::json_tree;

#[test]
fn without_masks_a_key_is_a_term() {
    for value in [json!("a"), json!(1), json!(true)] {
        let expected = json!({"term": {"k": {"value": value}}});
        assert_eq!(dsl(&[], "k", &value), expected);
    }
}

#[test]
fn what_lacks_a_field_or_a_text_is_an_unknown_query() {
    let bodies: [Value; 3] = [
        json!({}),
        json!({"field": "k"}),
        json!({"field": "k", "value": 1}),
    ];
    for body in bodies {
        let node = json_tree::parse(&body.to_string()).unwrap();
        assert_eq!(parse(&node).unwrap_err().reason, "unknown query [_showing]");
    }
    let node = json_tree::parse(r#"{"field": "k", "value": "x"}"#).unwrap();
    let Query::Showing(found) = parse(&node).unwrap() else {
        unreachable!()
    };
    assert_eq!((&*found.field, &*found.value), ("k", "x"));
}
