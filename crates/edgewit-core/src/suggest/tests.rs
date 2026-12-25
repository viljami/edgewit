use rstest::rstest;

use super::*;

const NAMES: [&str; 4] = ["mode", "missing", "nested", "nested_path"];

#[rstest]
#[case::one("modes", " did you mean [mode]?")]
#[case::the_nearest_first("nested_pat", " did you mean any of [nested_path, nested]?")]
#[case::half_is_too_far("moxx", "")]
#[case::none("type", "")]
#[case::a_swap_is_two_edits("moed", "")]
#[case::empty("", "")]
fn names_spelled_alike_are_suggested(#[case] unknown: &str, #[case] expected: &str) {
    assert_eq!(did_you_mean(unknown, &NAMES), expected);
}

#[test]
fn equally_near_names_come_in_order() {
    assert_eq!(
        did_you_mean("abcx", &["abcz", "abca"]),
        " did you mean any of [abca, abcz]?"
    );
}

const OTHER: &str = " please check that any required plugins are installed, or check the breaking changes documentation for removed settings";

/// Recorded on OpenSearch 3.10.1: a setting must be more alike than a parameter.
#[rstest]
#[case::near("index.number_of_shard", " did you mean [index.number_of_shards]?")]
#[case::one_part("index.hiden_x", " did you mean [index.hidden]?")]
#[case::too_far("index.max_widow", OTHER)]
#[case::not_in_edgewit("index.format", OTHER)]
fn a_setting_is_suggested_when_it_is_very_near(#[case] unknown: &str, #[case] expected: &str) {
    let reason = unknown_setting(unknown).reason;
    assert_eq!(reason, format!("unknown setting [{unknown}]{expected}"));
}

#[test]
fn a_name_is_suggested_once() {
    assert_eq!(
        did_you_mean("humn", &["human", "x", "human"]),
        " did you mean [human]?"
    );
}

/// Names that a parser does not have, in OpenSearch's words.
#[rstest]
#[case::object(known::object("slice"), vec!["field", "id", "max"])]
#[case::aggregation(known::aggregation("geotile_grid"), vec!["bounds", "field", "missing", "precision", "shard_size", "size", "valueType", "value_type"])]
#[case::source(known::source("histogram"), vec!["field", "interval", "missing_bucket", "missing_order", "order", "script", "value_type"])]
#[case::rule(known::rule("any_of"), vec!["filter", "intervals"])]
#[case::none(known::object("nothing"), vec![])]
fn each_object_has_its_own_fields(#[case] found: Vec<&str>, #[case] expected: Vec<&str>) {
    assert_eq!(found, expected);
}

#[rstest]
#[case::query(known::queries(), "mtach", " did you mean [match]?")]
#[case::aggregation(known::aggregations(), "avgg", " did you mean [avg]?")]
fn a_kind_is_suggested(#[case] known: Vec<&str>, #[case] unknown: &str, #[case] expected: &str) {
    assert_eq!(did_you_mean(unknown, &known), expected);
}
