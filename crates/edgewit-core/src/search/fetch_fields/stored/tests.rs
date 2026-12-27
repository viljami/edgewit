use rstest::rstest;
use serde_json::{Value, json};

use super::{check, of_document, of_hit};
use crate::{
    catalog::IndexMeta,
    error::{ErrorKind, told::told},
    mapping::Mappings,
    search::{
        fetch_fields,
        request::{self, SearchRequest},
    },
};

fn kept(field: Value) -> Value {
    let mut field = field;
    field["store"] = true.into();
    field
}

fn index() -> IndexMeta {
    let keyword = kept(json!({"type": "keyword"}));
    let mut meta = IndexMeta::new("i").unwrap();
    meta.mappings = Mappings::parse(&json!({"_source": {"excludes": ["k"]}, "properties": {
        "k": keyword,
        "plain": {"type": "keyword"},
        "w": kept(json!({"type": "wildcard"})),
        "a": {"type": "alias", "path": "k"},
        "o": {"properties": {"n": kept(json!({"type": "long"}))}},
        "at": {"type": "nested", "properties": {"k": keyword}},
        "bin": kept(json!({"type": "binary"})),
        "plain_bin": {"type": "binary", "doc_values": true},
        "point": kept(json!({"type": "geo_point"})),
        "flat": kept(json!({"type": "xy_point"})),
        "cents": kept(json!({"type": "scaled_float", "scaling_factor": 100})),
        "range": kept(json!({"type": "integer_range"})),
        "ips": kept(json!({"type": "ip_range"})),
        "vector": kept(json!({"type": "knn_vector", "dimension": 2})),
    }}))
    .unwrap();
    meta
}

const DOCUMENT: &str = r#"{"k": ["b", "a", "b"], "plain": "p", "w": "w", "o": [{"n": 2}, {"n": 1}], "at": [{"k": "in"}],
    "bin": ["AQ==", null], "plain_bin": "AQ==", "point": "1.123456789,2", "flat": [{"x": 1, "y": 2.5}, "3,4"],
    "cents": 7.126, "range": [{"gte": 1, "lt": 5}, {"gt": 7}], "ips": "10.0.0.0/30", "vector": [1, 2.5]}"#;

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

#[rstest]
#[case::as_written(&["k"], json!({"k": ["b", "a", "b"]}))]
#[case::by_an_alias(&["a"], json!({"a": ["b", "a", "b"]}))]
#[case::by_a_pattern(&["o.*", "no*"], json!({"o.n": [2, 1]}))]
#[case::kept_nowhere(&["plain", "w", "plain_bin", "at.k", "nope"], json!({}))]
#[case::binary(&["bin"], json!({"bin": ["AQ=="]}))]
#[case::places(&["point", "flat"], json!({"point": ["1.123456789, 2.0"], "flat": ["XYPoint(1.0,2.5)", "XYPoint(3.0,4.0)"]}))]
#[case::scaled(&["cents"], json!({"cents": [7.13]}))]
#[case::ranges(&["range", "ips"], json!({"range": ["[1 : 5)", "(7 : 2147483647]"], "ips": ["[10.0.0.0 : 10.0.0.3]"]}))]
#[case::vector(&["vector"], json!({"vector": [[1.0, 2.5]]}))]
fn stored_fields_are_shown_as_they_are_kept(#[case] asked: &[&str], #[case] expected: Value) {
    let shown = of_hit((&index(), ""), ("1", DOCUMENT.as_bytes()), &names(asked)).unwrap();
    assert_eq!(Value::Object(shown), expected);
}

#[test]
fn an_object_has_its_own() {
    let object = br#"{"k": "root", "at": {"k": "in"}}"#;
    let shown = of_hit((&index(), "at"), ("", object), &names(&["*"])).unwrap();
    assert_eq!(Value::Object(shown), json!({"at.k": ["in"]}));
}

#[rstest]
#[case::its_name(&["k", "o.n", "plain"], json!({"k": ["b", "a", "b"], "o.n": [2, 1]}))]
#[case::other_names(&["a", "o.*", "*"], json!({}))]
fn a_document_shows_those_of_that_very_name(#[case] asked: &[&str], #[case] expected: Value) {
    let shown = of_document(&index().mappings, ("1", DOCUMENT), &names(asked)).unwrap();
    assert_eq!(Value::Object(shown), expected);
}

#[test]
fn an_object_is_no_field() {
    let (meta, asked) = (index(), names(&["k", "o"]));
    let why = "illegal_argument_exception field [o] isn't a leaf field";
    let hit = of_hit((&meta, ""), ("1", DOCUMENT.as_bytes()), &asked).unwrap_err();
    assert_eq!(told(&hit), why);
    let document = of_document(&meta.mappings, ("1", DOCUMENT), &asked).unwrap_err();
    assert_eq!(told(&document), why);
}

fn asked(body: &Value) -> SearchRequest {
    let body = request::body(body.to_string().as_bytes()).unwrap();
    request::search(body.as_ref(), None, None).unwrap()
}

#[rstest]
#[case::alone(json!({}), json!({"k": ["b", "a", "b"]}))]
#[case::before_doc_values(json!({"docvalue_fields": ["k", "plain"]}), json!({"k": ["b", "a", "b", "a", "b"], "plain": ["p"]}))]
#[case::beside_fields(json!({"fields": ["plain", "k"]}), json!({"k": ["b", "a", "b"], "plain": ["p"]}))]
fn other_fields_come_after_the_stored(#[case] mut body: Value, #[case] expected: Value) {
    body["stored_fields"] = "k".into();
    let document = ("1", DOCUMENT.as_bytes());
    let shown = fetch_fields::of_hit((&index(), ""), document, &asked(&body)).unwrap();
    assert_eq!(Value::Object(shown), expected);
}

#[rstest]
#[case::nothing(json!({"docvalue_fields": ["k"], "_source": false}), None)]
#[case::source(json!({"_source": ["k"]}), Some("[stored_fields] cannot be disabled if [_source] is requested"))]
#[case::fields(json!({"fields": ["k"]}), Some("[stored_fields] cannot be disabled when using the [fields] option"))]
fn none_goes_without_what_reads_the_source(#[case] mut body: Value, #[case] why: Option<&str>) {
    check("i", &asked(&body)).unwrap();
    body["stored_fields"] = "_none_".into();
    let refused = check("i", &asked(&body)).err();
    let cause = refused.map(|refused| refused.detail.unwrap().cause.unwrap());
    assert!(
        cause
            .iter()
            .all(|cause| cause.kind == ErrorKind::SearchException)
    );
    assert_eq!(cause.map(|cause| cause.reason).as_deref(), why);
}
