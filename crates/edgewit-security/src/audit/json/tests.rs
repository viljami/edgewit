use rstest::rstest;

use super::Json;

#[test]
fn fields_keep_document_order() {
    let json =
        Json::parse(r#"{"z": 1, "a": [true, null, "x"], "m": {"b": 2.5, "a": -3}}"#).unwrap();
    assert_eq!(
        json.to_text(),
        r#"{"z":1,"a":[true,null,"x"],"m":{"b":2.5,"a":-3}}"#
    );
}

#[test]
fn a_repeated_key_keeps_its_place_and_last_value() {
    let json = Json::parse(r#"{"a": 1, "b": 2, "a": 3}"#).unwrap();
    assert_eq!(json.to_text(), r#"{"a":3,"b":2}"#);
}

#[rstest]
#[case::objects_in_any_order(r#"{"a": 1, "b": 2}"#, r#"{"b": 2, "a": 1}"#, true)]
#[case::different_values(r#"{"a": 1}"#, r#"{"a": 2}"#, false)]
#[case::extra_field(r#"{"a": 1}"#, r#"{"a": 1, "b": 2}"#, false)]
#[case::arrays_in_order(r"[1, 2]", r"[2, 1]", false)]
#[case::integer_and_float(r"1", r"1.0", false)]
fn equality(#[case] a: &str, #[case] b: &str, #[case] equal: bool) {
    assert_eq!(Json::parse(a).unwrap() == Json::parse(b).unwrap(), equal);
}
