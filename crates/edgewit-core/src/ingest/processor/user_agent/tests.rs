//! `user_agent`, against what OpenSearch 3.10.1 answers.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run_with};

/// One string made from each expression of the lists, with OpenSearch's fields for it under `"ecs": false`.
const RECORDED: &str = include_str!("tests/opensearch.jsonl");

const CHROME: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_9_2) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/33.0.1750.149 Safari/537.36";
const FIREFOX: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:121.0) Gecko/20100101 Firefox/121.0";

fn run(mut options: Value, source: &Value) -> Result<Value, String> {
    options["field"] = json!("a");
    run_with(&json!([{"user_agent": options}]), source, &[])
        .map(|out| out.unwrap()["user_agent"].clone())
}

#[test]
fn every_list_reads_strings_as_opensearch_does() {
    // Every fifth, since a debug build needs milliseconds for each. The compat suite runs them all.
    for line in RECORDED.lines().step_by(5) {
        let mut expected: Value = serde_json::from_str(line).unwrap();
        let source = json!({"a": expected["a"].take()});
        expected.as_object_mut().unwrap().remove("a");
        assert_eq!(
            run(json!({"ecs": false}), &source),
            Ok(expected),
            "{source}"
        );
    }
}

#[rstest]
#[case::all_parts(json!({}), CHROME, json!({
    "name": "Chrome", "original": CHROME, "version": "33.0.1750.149", "device": {"name": "Mac"},
    "os": {"name": "Mac OS X", "version": "10.9.2", "full": "Mac OS X 10.9.2"}}))]
#[case::an_empty_part_keeps_its_dot(json!({}), FIREFOX, json!({
    "name": "Firefox", "original": FIREFOX, "version": "121.0.", "device": {"name": "Other"},
    "os": {"name": "Windows", "version": "10", "full": "Windows 10"}}))]
#[case::no_system(json!({}), "curl/8.5.0", json!({
    "name": "curl", "original": "curl/8.5.0", "version": "8.5.0", "device": {"name": "Other"}}))]
#[case::nothing_known(json!({}), "foo", json!({"name": "Other", "original": "foo", "device": {"name": "Other"}}))]
#[case::a_system_without_version(json!({"properties": ["os"]}), "Linux", json!({"os": {"name": "Linux"}}))]
#[case::chosen_in_any_case(json!({"properties": ["NAME", "Version"]}), CHROME, json!({"name": "Chrome", "version": "33.0.1750.149"}))]
#[case::names_of_the_older_fields(json!({"properties": ["os_name", "major", "build"]}), CHROME, json!({}))]
#[case::the_older_fields(json!({"ecs": false, "properties": ["os_name", "os", "major", "original", "version"]}), CHROME,
    json!({"os_name": "Mac OS X", "os": "Mac OS X 10.9.2", "major": "33"}))]
#[case::the_built_in_file(json!({"regex_file": "_default_", "properties": ["name"]}), CHROME, json!({"name": "Chrome"}))]
fn the_fields_are_those_of_opensearch(
    #[case] options: Value,
    #[case] text: &str,
    #[case] expected: Value,
) {
    assert_eq!(run(options, &json!({"a": text})), Ok(expected));
}

#[rstest]
#[case(json!({}), json!({"a": 5}), Err("field [a] of type [java.lang.Integer] cannot be cast to [java.lang.String]"))]
#[case(json!({}), json!({"a": null}), Err("field [a] is null, cannot parse user-agent."))]
#[case(json!({}), json!({}), Err("field [a] not present as part of path [a]"))]
#[case(json!({"ignore_missing": true}), json!({"a": null}), Ok(Value::Null))]
#[case(json!({"ignore_missing": true}), json!({}), Ok(Value::Null))]
fn a_field_without_text_is_refused_or_left_alone(
    #[case] options: Value,
    #[case] source: Value,
    #[case] expected: Result<Value, &str>,
) {
    assert_eq!(run(options, &source), expected.map_err(str::to_owned));
}

#[rstest]
#[case(json!({}), "[field] required property is missing")]
#[case(json!({"field": "a", "properties": ["name", "foo"]}),
    "[properties] illegal property value [foo]. valid values are [NAME, MAJOR, MINOR, PATCH, OS, OS_NAME, OS_MAJOR, OS_MINOR, DEVICE, BUILD, ORIGINAL, VERSION]")]
#[case(json!({"field": "a", "properties": "name"}), "[properties] property isn't a list, but of type [java.lang.String]")]
#[case(json!({"field": "a", "ecs": "x"}), "[ecs] property isn't a boolean, but of type [java.lang.String]")]
#[case(json!({"field": "a", "regex_file": "x.yml"}), "[regex_file] regex file [x.yml] doesn't exist (has to exist at node startup)")]
fn bad_options_are_refused(#[case] options: Value, #[case] reason: &str) {
    assert_eq!(refusal(&json!({"user_agent": options})), reason);
}
