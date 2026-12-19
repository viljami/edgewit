//! Options read with OpenSearch's errors.

use serde_json::{Value, json};

use super::Config;

fn config(options: &Value) -> Config {
    Config::new(
        "lowercase",
        Some("t1".into()),
        options.as_object().cloned().unwrap_or_default(),
    )
}

#[test]
fn a_missing_option_names_the_processor_tag_and_option() {
    let error = config(&json!({})).string("field").unwrap_err();
    assert_eq!(error.reason, "[field] required property is missing");
    assert_eq!(
        error.metadata(),
        [
            ("processor_type", "lowercase".to_owned()),
            ("processor_tag", "t1".to_owned()),
            ("property_name", "field".to_owned())
        ]
    );
}

#[test]
fn options_of_the_wrong_type_are_named_by_their_java_type() {
    let mut options = config(&json!({"field": 1, "ignore_missing": "true"}));
    assert_eq!(
        options.string("field").unwrap_err().reason,
        "[field] property isn't a string, but of type [java.lang.Integer]"
    );
    assert_eq!(
        options.boolean("ignore_missing", false).unwrap_err().reason,
        "[ignore_missing] property isn't a boolean, but of type [java.lang.String]"
    );
}

#[test]
fn unknown_options_are_refused_in_sorted_order() {
    let mut options = config(&json!({"field": "a", "foo": 1, "bar": 2}));
    assert_eq!(options.string("field").ok().as_deref(), Some("a"));
    assert_eq!(
        options.finish().unwrap_err().reason,
        "processor [lowercase] doesn't support one or more provided configuration parameters [bar, foo]"
    );
}

#[test]
fn strings_take_one_string_or_a_list() {
    assert_eq!(
        config(&json!({"f": "a"})).strings("f").ok(),
        Some(vec!["a".to_owned()])
    );
    assert_eq!(
        config(&json!({"f": ["a", "b"]})).strings("f").ok(),
        Some(vec!["a".to_owned(), "b".to_owned()])
    );
}
