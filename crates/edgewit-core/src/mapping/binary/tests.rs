//! The Base64 that `binary` fields read, and what their mapping keeps. The refusals are in the compat tests
//! (`binary_fields.rs`).

use rstest::rstest;
use serde_json::{Value, json};

use super::{decode, encode};
use crate::mapping::{FieldType, Mappings};

#[rstest]
#[case::empty("", Some(&[][..]))]
#[case::padded("AQ==", Some(&[1][..]))]
#[case::two_bytes("AQI=", Some(&[1, 2][..]))]
#[case::three_bytes("AQID", Some(&[1, 2, 3][..]))]
#[case::one_after_the_other("AQ==AQID", Some(&[1, 1, 2, 3][..]))]
#[case::spaces_between_groups(" AQID \n AQ== ", Some(&[1, 2, 3, 1][..]))]
#[case::bits_left_over("AR==", Some(&[1][..]))]
#[case::unpadded("AQ", None)]
#[case::half_padded("AQ=", None)]
#[case::space_in_a_group("AQ ID", None)]
#[case::url_alphabet("_-__", None)]
#[case::beyond_ascii("äöäö", None)]
fn base64_is_read_as_jackson_does(#[case] text: &str, #[case] expected: Option<&[u8]>) {
    assert_eq!(decode(text).as_deref(), expected);
}

#[test]
fn bytes_show_without_padding() {
    assert_eq!(encode(&[1]), "AQ");
    assert_eq!(encode(&[0xfb, 0xff]), "+/8");
}

#[rstest]
#[case::nothing(json!({}), false, json!({}))]
#[case::index(json!({"index": true}), false, json!({}))]
#[case::off(json!({"store": false, "doc_values": "false"}), false, json!({}))]
#[case::stored(json!({"store": "true"}), true, json!({"store": true}))]
#[case::doc_values(json!({"doc_values": true, "store": false}), true, json!({"doc_values": true}))]
fn values_are_kept_when_asked(#[case] params: Value, #[case] kept: bool, #[case] shown: Value) {
    let field = |params: &Value| {
        let mut field = json!({"type": "binary"});
        field
            .as_object_mut()
            .unwrap()
            .extend(params.as_object().unwrap().clone());
        json!({"properties": {"b": field}})
    };
    let mappings = Mappings::parse(&field(&params)).unwrap();
    assert_eq!(mappings.properties["b"], FieldType::Binary(kept));
    assert_eq!(mappings.render()["properties"], field(&shown)["properties"]);
}
