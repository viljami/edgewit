use edgewit_core::{mapping::Mappings, sql::rows::Column};
use serde_json::{Value, json};

use super::{merged, source};

#[test]
fn a_source_has_what_a_statement_may_ask_of_its_hit() {
    let hit = json!({
        "_index": "a", "_id": "1", "_score": 0.5, "_source": {"k": "x"},
        "highlight": {"k": ["<em>x</em>"]}, "matched_queries": ["full text match(k, \"x\")"],
    });
    let bare = json!({"_index": "a", "_id": "2", "_score": null, "_source": {"k": "y"}});

    assert_eq!(
        source(&hit),
        json!({
            "k": "x", "_id": "1", "_index": "a", "_score": 0.5,
            "highlighted parts": {"k": ["<em>x</em>"]}, "full text match(k, \"x\")": true,
        })
    );
    assert_eq!(source(&bare), json!({"k": "y", "_id": "2", "_index": "a"}));
}

fn index(name: &str, properties: &Value) -> (String, Mappings) {
    let mappings = Mappings::parse(&json!({ "properties": properties })).unwrap_or_default();
    (name.to_owned(), mappings)
}

/// The type of the column `name` of an index with `mappings`.
fn shown(mappings: &Mappings, name: &str) -> Option<&'static str> {
    let column = Column::of_field(name.to_owned(), mappings)?;
    Some(column.kind.name())
}

#[test]
fn of_several_indices_the_first_says_what_a_field_is() {
    let plain = json!({"x": {"properties": {"n": {"type": "long"}}}, "k": {"type": "keyword"}});
    let nested = json!({"x": {"type": "nested", "properties": {"n": {"type": "integer"}}}, "l": {"type": "nested"}});
    let (plain, nested) = (index("a", &plain), index("b", &nested));

    let first_plain = merged(&[plain.clone(), nested.clone()]);
    let first_nested = merged(&[nested, plain]);

    let types = |mappings: &Mappings| ["x", "x.n", "k", "l"].map(|name| shown(mappings, name));
    assert_eq!(
        types(&first_plain),
        [
            Some("object"),
            Some("long"),
            Some("keyword"),
            Some("nested")
        ]
    );
    assert_eq!(
        types(&first_nested),
        [
            Some("nested"),
            Some("integer"),
            Some("keyword"),
            Some("nested")
        ]
    );
}
