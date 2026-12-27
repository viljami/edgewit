use rstest::rstest;
use serde_json::{Value, json};

use crate::mapping::Mappings;

fn mapped(more: &Value) -> Result<Mappings, String> {
    let mut field = json!({"type": "version"});
    for (name, value) in more.as_object().unwrap() {
        field[name] = value.clone();
    }
    Mappings::parse(&json!({"properties": {"v": field}})).map_err(|error| error.reason)
}

#[rstest]
#[case::nothing(json!({}), json!({"index": true, "type": "version"}))]
#[case::defaults(json!({"doc_values": true, "store": false}), json!({"index": true, "type": "version"}))]
#[case::others(
    json!({"index": false, "doc_values": "false", "store": true, "copy_to": "z", "meta": {"unit": "x"}}),
    json!({"index": false, "doc_values": false, "store": true, "copy_to": ["z"], "meta": {"unit": "x"}, "type": "version"})
)]
#[case::forgotten(json!({"boost": 2, "similarity": "boolean"}), json!({"index": true, "type": "version"}))]
fn a_mapping_shows_the_parameters(#[case] given: Value, #[case] shown: Value) {
    let mappings = mapped(&given).unwrap();
    assert!(mappings.is_version("v"));
    assert_eq!(mappings.render()["properties"]["v"], shown);
}

#[rstest]
#[case::unknown(json!({"null_value": "1.0.0"}), "unknown parameter [null_value] on mapper [v] of type [version]")]
#[case::null(json!({"doc_values": null}), "[doc_values] on mapper [v] of type [version] must not have a [null] value")]
#[case::no_flag(json!({"index": "x"}), "Failed to parse value [x] as only [true] or [false] are allowed.")]
fn a_wrong_parameter_is_refused(#[case] given: Value, #[case] why: &str) {
    assert_eq!(mapped(&given).unwrap_err(), why);
}
