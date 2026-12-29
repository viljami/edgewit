use rstest::rstest;
use serde_json::{Value, json};

use super::Frame;

fn given(columns: &Value, rows: &Value) -> Value {
    json!({"column_metas": columns, "rows": rows, "other": 1})
}

fn one(kind: &str, value: &Value) -> Value {
    let column = json!([{"name": "a", "column_type": kind}]);
    given(
        &column,
        &json!([{"values": [{"column_type": kind, "value": value}]}]),
    )
}

#[test]
fn a_table_is_shown_as_it_was_given() {
    let columns = json!([
        {"name": "a", "column_type": "double"}, {"name": "b", "column_type": "LONG"},
        {"name": "c", "column_type": "STRING"}, {"name": "d", "column_type": "BOOLEAN"},
        {"name": "e", "column_type": "NULL"},
    ]);
    let rows = json!([{"values": [
        {"column_type": "DOUBLE", "value": 1.5}, {"column_type": "LONG", "value": 7},
        {"column_type": "STRING", "value": "x"}, {"column_type": "BOOLEAN", "value": true},
        {"column_type": "NULL"},
    ]}]);
    let mut shown = given(&columns, &rows);
    let frame = Frame::read(&shown).unwrap();
    shown.as_object_mut().unwrap().remove("other");
    shown["column_metas"][0]["column_type"] = json!("DOUBLE");
    assert_eq!(frame.show(), shown);
}

#[rstest]
#[case::text("DOUBLE", json!("1.5"), 1.5)]
#[case::whole("INTEGER", json!(3), 3.0)]
#[case::a_part_is_cut_off("LONG", json!(3.9), 3.0)]
#[case::float("FLOAT", json!(-2.5), -2.5)]
fn a_number_is_read(#[case] kind: &str, #[case] value: Value, #[case] expected: f64) {
    let table = Frame::read(&one(kind, &value)).unwrap().numbers().unwrap();
    assert_eq!(table.names, ["a"]);
    assert_eq!(json!(table.rows), json!([[expected]]));
}

const EMPTY: &str = "Input data frame should not be null or empty";
const WIDE: &str = "names.length != values.length, names = 1, values = ";
const COLUMN: &str = "wrong column type, expect column_type field but got value";

#[rstest]
#[case::nothing(json!({}), 400, EMPTY)]
#[case::no_rows(given(&json!([{"name": "a", "column_type": "LONG"}]), &json!([])), 400, EMPTY)]
#[case::text(one("STRING", &json!("x")), 500, "the value isn't Double type")]
#[case::flag(one("BOOLEAN", &json!(true)), 500, "the value isn't Double type")]
#[case::no_text(one("DOUBLE", &json!("x")), 400, "For input string: \"x\"")]
#[case::type_of_a_column(given(&json!([{"name": "a", "column_type": "zz"}]), &json!([])), 400,
    "No enum constant org.opensearch.ml.common.dataframe.ColumnType.ZZ")]
#[case::narrow(given(&json!([{"name": "a", "column_type": "LONG"}]), &json!([{"values": []}])), 400,
    &format!("{WIDE}0"))]
#[case::type_of_a_value(given(&json!([{"name": "a", "column_type": "LONG"}]), &json!([{"values": [{"column_type": "zz", "value": 1}]}])), 400, &format!("{WIDE}0"))]
#[case::no_type(given(&json!([]), &json!([{"values": [{"value": 1}]}])), 400, COLUMN)]
#[case::no_value(given(&json!([]), &json!([{"values": [{"column_type": "LONG"}]}])), 400,
    "wrong column value, expect value field but got null")]
#[case::twice(given(&json!([{"name": "a", "column_type": "LONG"}, {"name": "a", "column_type": "LONG"}]), &json!([{"values": [{"column_type": "LONG", "value": 1}, {"column_type": "LONG", "value": 1}]}])), 400,
    "Two columns have the same name")]
#[case::rows_as_text(given(&json!([]), &json!("x")), 400,
    "Failed to parse object: expecting token of type [START_ARRAY] but found [VALUE_STRING]")]
fn a_table_that_cannot_be_used(#[case] table: Value, #[case] status: u16, #[case] reason: &str) {
    let fault = Frame::read(&table).and_then(|frame| frame.numbers());
    let fault = fault.unwrap_err();
    assert_eq!((fault.status, fault.reason.as_str()), (status, reason));
}

#[test]
fn documents_are_rows() {
    let documents = [json!({"b": 1, "a": 1.5}), json!({"a": 2.5, "b": 2})];
    let frame = Frame::of_documents(&documents).unwrap();
    let columns = [("a".to_owned(), "DOUBLE"), ("b".to_owned(), "INTEGER")];
    assert_eq!(frame.columns, columns);
    let table = frame.numbers().unwrap();
    assert_eq!(json!(table.rows), json!([[1.5, 1.0], [2.5, 2.0]]));
}

const TYPE: &str = "the same field has different data type";

#[rstest]
#[case::none(json!([]), "No document found")]
#[case::empty(json!([{}]), "columnMetas array is null or empty")]
#[case::a_field_less(json!([{"a": 1, "b": 1}, {"a": 1}]), "input item map size is different in the map")]
#[case::another_field(json!([{"a": 1}, {"b": 1}]),
    "field of input item doesn't exist in columns, filed:a")]
#[case::parts_and_wholes(json!([{"a": 1}, {"a": 1.5}]), TYPE)]
#[case::large(json!([{"a": 1}, {"a": 3_000_000_000_i64}]), TYPE)]
#[case::null(json!([{"a": 1}, {"a": null}]), TYPE)]
#[case::list(json!([{"a": [1]}]), "unsupported type:java.util.ArrayList")]
#[case::object(json!([{"a": {"b": 1}}]), "unsupported type:java.util.HashMap")]
#[case::larger(json!([{"a": u64::MAX}]), "unsupported type:java.math.BigInteger")]
fn documents_that_make_no_table(#[case] documents: Value, #[case] reason: &str) {
    let fault = Frame::of_documents(documents.as_array().unwrap()).unwrap_err();
    assert_eq!(fault.reason, reason);
}

#[test]
fn a_number_of_32_bits_is_not_too_large() {
    let size = |value: f64| {
        let frame = Frame::of_documents(&[json!({"a": 1.5, "b": value})]).unwrap();
        frame.numbers().unwrap().check_size().is_ok()
    };
    let most = f64::from(f32::MAX);
    assert_eq!(
        [size(most), size(-most), size(most * 1.001)],
        [true, true, false]
    );
}
