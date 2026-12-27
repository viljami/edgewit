use rstest::rstest;
use serde_json::{Value, json};

use super::{Settings, check, read, render};
use crate::{error::told::told, json_tree};

fn settings(given: &Value) -> Settings {
    read(&json_tree::parse(&given.to_string()).unwrap()).unwrap()
}

#[test]
fn names_with_dots_and_objects_are_the_same() {
    let nested = settings(
        &json!({"index": {"number_of_shards": 2, "routing": {"allocation.x": [1, "b", null]}, "codec": null}}),
    );
    let dotted = settings(&json!({
        "index.number_of_shards": "2", "index.routing.allocation.x": ["1", "b", null], "index.codec": null
    }));
    assert_eq!(nested, dotted);
    assert_eq!(
        render(&dotted),
        json!({"index": {
            "number_of_shards": "2", "routing": {"allocation": {"x": ["1", "b", null]}}, "codec": null
        }})
    );
}

/// A setting below one that has a value of its own is not shown.
#[test]
fn a_value_keeps_its_place() {
    let both = settings(&json!({"a": 1, "a.b": 2}));
    assert_eq!(render(&both), json!({"a": "1"}));
}

#[rstest]
#[case(json!({"index.number_of_shards": 2}), "")]
#[case(json!({"index.number_of_shards": 2, "number_of_replicas": 0}), "settings_exception unknown setting [number_of_replicas] did you mean [index.number_of_replicas]?")]
#[case(json!({"number_of_shards": "x"}), "settings_exception unknown setting [number_of_shards] did you mean [index.number_of_shards]?")]
#[case(json!({"codec": "x"}), "settings_exception unknown setting [codec] please check that any required plugins are installed, or check the breaking changes documentation for removed settings")]
#[case(json!({"index.nope": 1}), "settings_exception unknown setting [index.nope] did you mean [index.codec]?")]
fn each_setting_needs_its_index(#[case] given: Value, #[case] refusal: &str) {
    let refused = check(&settings(&given)).map_or_else(|error| told(&error), |()| String::new());
    assert_eq!(refused, refusal);
}
