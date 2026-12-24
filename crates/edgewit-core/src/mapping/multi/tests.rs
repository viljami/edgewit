use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    fields::{self, Indexed},
    mapping::{MappingUpdate, Mappings},
};

fn mappings(field: &Value) -> Mappings {
    Mappings::parse(&json!({"properties": {"f": field}})).unwrap()
}

/// Two numbers are not the coordinates of a point: each is one value, and no point.
#[test]
fn a_multi_field_reads_one_item_at_a_time() {
    let field =
        json!({"type": "long", "fields": {"p": {"type": "geo_point", "ignore_malformed": true}}});
    let paths = |value: Value| -> Vec<String> {
        let source = json!({ "f": value }).to_string();
        let found = fields::extract(&mappings(&field), "1", &source).into_iter();
        found.map(|(path, _)| path).collect()
    };
    assert_eq!(paths(json!([1, 2])), ["f", "f"]);
    assert_eq!(paths(json!(["1", 2])), ["f", "f", "f.p"]);
}

#[test]
fn an_empty_list_is_no_fields() {
    let plain = json!({"type": "long"});
    let field = json!({"type": "long", "fields": []});
    assert_eq!(mappings(&field), mappings(&plain));
}

/// The keywords that `{"f": value}` has, by path.
fn words(field: &Value, value: &Value) -> Vec<(String, String)> {
    let source = json!({ "f": value }).to_string();
    let found = fields::extract(&mappings(field), "1", &source).into_iter();
    found
        .filter_map(|(path, value)| match value {
            Indexed::Keyword(text) if path != "f" => Some((path, text)),
            _ => None,
        })
        .collect()
}

#[rstest]
#[case::number(json!({"type": "long"}), json!([1.5, "2"]), &["1.5", "2"])]
#[case::skipped(json!({"type": "long", "ignore_malformed": true}), json!("x"), &["x"])]
#[case::point(json!({"type": "geo_point"}), json!([1, 2]), &["s02equ04ven0"])]
#[case::points(json!({"type": "geo_point"}), json!(["1,2", "2,1"]), &["[s01mtw037ms0,s02equ04ven0]"])]
#[case::no_point(json!({"type": "geo_point", "ignore_malformed": true}), json!("x,y"), &[])]
#[case::no_value(json!({"type": "geo_point"}), json!(null), &[])]
#[case::shape(json!({"type": "geo_shape"}), json!("POINT(1 2)"), &[])]
#[case::completion(json!({"type": "completion"}), json!({"input": ["a", "b"], "weight": 2}), &["a", "b"])]
#[case::one_text(json!({"type": "completion"}), json!("a"), &["a"])]
fn a_multi_field_has_the_value(
    #[case] mut field: Value,
    #[case] value: Value,
    #[case] expected: &[&str],
) {
    field["fields"] = json!({"k": {"type": "keyword"}});
    let expected: Vec<_> = expected
        .iter()
        .map(|word| ("f.k".to_owned(), (*word).to_owned()))
        .collect();
    assert_eq!(words(&field, &value), expected);
}

#[test]
fn a_multi_field_has_its_own_null_value_and_multi_fields() {
    let field = json!({"type": "ip", "fields": {
        "n": {"type": "keyword", "null_value": "none"},
        "d": {"type": "long", "fields": {"er": {"type": "keyword"}}},
    }});

    assert_eq!(words(&field, &json!(null)), [("f.n".into(), "none".into())]);
    let field = json!({"type": "keyword", "fields": {"d": field["fields"]["d"]}});
    assert_eq!(words(&field, &json!("7")), [("f.d.er".into(), "7".into())]);
}

#[rstest]
#[case::text(json!("k"), "expected map for property [fields] on field [k] or [fields] but got a class java.lang.String")]
#[case::list(json!(["k"]), "expected map for property [fields] on field [[k]] or [fields] but got a class java.util.ArrayList")]
#[case::no_type(json!({"k": {}}), "no type specified for property [k]")]
#[case::object(json!({"k": {"type": "object"}}), "Type [object] cannot be used in multi field")]
#[case::nested(json!({"k": {"type": "nested"}}), "Type [nested] cannot be used in multi field")]
#[case::flat(json!({"k": {"type": "flat_object"}}), "Type [flat_object] cannot be used in multi field")]
fn what_fields_refuses(#[case] given: Value, #[case] reason: &str) {
    let field = json!({"type": "long", "fields": given});
    let error = Mappings::parse(&json!({"properties": {"f": field}})).unwrap_err();
    assert_eq!(error.reason, reason);
}

fn merged(from: &Value, to: &Value) -> Result<Value, String> {
    let mut mappings = mappings(from);
    let update = MappingUpdate::parse(&json!({"properties": {"f": to}})).unwrap();
    let merged = mappings.merge(&update).map_err(|error| error.reason);
    merged.map(|()| mappings.render()["properties"]["f"].clone())
}

#[rstest]
#[case::first(json!({"type": "long"}))]
#[case::another(json!({"type": "long", "fields": {"a": {"type": "keyword"}}}))]
fn an_update_adds_multi_fields(#[case] from: Value) {
    let to = json!({"type": "long", "fields": {"b": {"type": "text"}}});
    let mut expected = to.clone();
    if let Some(a) = from["fields"].get("a") {
        expected["fields"]["a"] = a.clone();
    }
    assert_eq!(merged(&from, &to), Ok(expected.clone()));
    // One that names none keeps them.
    assert_eq!(merged(&expected, &json!({"type": "long"})), Ok(expected));
}

#[test]
fn a_multi_field_keeps_its_type() {
    let field = |kind| json!({"type": "long", "fields": {"a": {"type": kind}}});
    assert_eq!(
        merged(&field("keyword"), &field("ip")).unwrap_err(),
        "mapper [f.a] cannot be changed from type [keyword] to [ip]"
    );
}
