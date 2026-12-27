use rstest::rstest;

use super::*;

#[rstest]
#[case::texts(r#"{"attributes":{"color":"blue"},"other":1}"#, &[("color", "blue")])]
#[case::as_java_writes_them(r#"{"attributes":{"a":1,"b":true,"c":1.50}}"#, &[("a", "1"), ("b", "true"), ("c", "1.5")])]
#[case::none("", &[])]
#[case::no_object(r#"{"attributes":"blue"}"#, &[])]
#[case::no_attributes("{}", &[])]
fn attributes_are_texts(#[case] body: &str, #[case] expected: &[(&str, &str)]) {
    let read = attributes(body.as_bytes()).unwrap();

    let read: Vec<(&str, &str)> = read
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    assert_eq!(read, expected);
}

/// OpenSearch fails on `null` with a 500, and takes a list as a text that no node has.
#[rstest]
#[case::null("null")]
#[case::a_list(r#"["blue"]"#)]
fn what_no_node_can_have_is_refused(#[case] value: &str) {
    let body = format!(r#"{{"attributes":{{"color":{value}}}}}"#);

    let refused = attributes(body.as_bytes()).unwrap_err();

    assert_eq!(
        OpenSearchError::from(refused).reason(),
        "attribute value for key [color] must be a text, a number or a boolean"
    );
}
