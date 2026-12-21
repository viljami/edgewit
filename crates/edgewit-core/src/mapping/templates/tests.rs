use rstest::rstest;
use serde_json::{Value, json};

use super::{DynamicTemplate, parse};
use crate::error::ErrorKind;

fn one(conf: &Value) -> DynamicTemplate {
    parse(&json!([{ "t": conf }])).unwrap().remove(0)
}

#[test]
fn templates_are_shown_as_opensearch_shows_them() {
    let given = json!([
        {"ids": {"match": "*_id", "mapping": {"type": "keyword"}}},
        {"any": {"match_mapping_type": "*", "mapping": {"type": "keyword"}}},
        {"named": {"match": "a", "match_mapping_type": "*", "mapping": {}}},
        {"re": {"match_pattern": "regex", "path_match": "^a\\..*$", "path_unmatch": "a.b", "unmatch": "c", "mapping": {}}},
    ]);
    let shown: Vec<Value> = parse(&given)
        .unwrap()
        .iter()
        .map(DynamicTemplate::render)
        .collect();

    assert_eq!(
        Value::Array(shown),
        json!([
            {"ids": {"match": "*_id", "mapping": {"type": "keyword"}}},
            {"any": {"match_mapping_type": "*", "mapping": {"type": "keyword"}}},
            {"named": {"match": "a", "mapping": {}}},
            {"re": {"path_match": "^a\\..*$", "unmatch": "c", "path_unmatch": "a.b", "match_pattern": "regex", "mapping": {}}},
        ])
    );
}

#[rstest]
#[case::no_mapping(json!([{"t": {"match": "a"}}]), ErrorKind::MapperParsingException, "template must have mapping set")]
#[case::no_selector(
    json!([{"t": {"unmatch": "b", "mapping": {"type": "keyword"}}}]),
    ErrorKind::MapperParsingException,
    "template must have match, path_match or match_mapping_type set {unmatch=b, mapping={type=keyword}}"
)]
#[case::unknown_parameter(
    json!([{"t": {"match": "a", "foo": 1, "mapping": {}}}]),
    ErrorKind::IllegalArgumentException,
    "Illegal dynamic template parameter: [foo]"
)]
#[case::unknown_type(
    json!([{"t": {"match_mapping_type": "number", "mapping": {}}}]),
    ErrorKind::IllegalArgumentException,
    "No field type matched on [number], possible values are [object, string, long, double, boolean, date, binary, knn_vector]"
)]
#[case::unknown_pattern(
    json!([{"t": {"match": "a", "match_pattern": "glob", "mapping": {}}}]),
    ErrorKind::IllegalArgumentException,
    "No matching pattern matched on [glob]"
)]
#[case::invalid_regex(
    json!([{"t": {"match": "(", "match_pattern": "regex", "mapping": {}}}]),
    ErrorKind::IllegalArgumentException,
    "Pattern [(] of type [regex] is invalid. Cannot create dynamic template [t]."
)]
#[case::unnamed(json!([{}]), ErrorKind::MapperParsingException, "A dynamic template must be defined with a name")]
#[case::two_names(
    json!([{"t": {"match": "a", "mapping": {}}, "u": {"match": "b", "mapping": {}}}]),
    ErrorKind::MapperParsingException,
    "A dynamic template must be defined with a name"
)]
#[case::not_an_array(
    json!({"t": {"match": "a", "mapping": {}}}),
    ErrorKind::MapperParsingException,
    "Dynamic template syntax error. An array of named objects is expected."
)]
fn invalid_templates_are_refused(
    #[case] given: Value,
    #[case] kind: ErrorKind,
    #[case] reason: &str,
) {
    let error = parse(&given).expect_err("refused");

    assert_eq!((error.kind, error.reason.as_str()), (kind, reason));
}

#[rstest]
#[case::name_wildcard(json!({"match": "*_id"}), "o.user_id", "user_id", "long", true)]
#[case::name_miss(json!({"match": "*_id"}), "o.count", "count", "long", false)]
#[case::unmatch(json!({"match": "*", "unmatch": "skip*"}), "skip_me", "skip_me", "string", false)]
#[case::path(json!({"path_match": "o.*"}), "o.a", "a", "long", true)]
#[case::path_is_the_full_path(json!({"path_match": "o.*"}), "a", "a", "long", false)]
#[case::path_unmatch(json!({"path_match": "o.*", "path_unmatch": "o.skip"}), "o.skip", "skip", "long", false)]
#[case::kind(json!({"match_mapping_type": "string"}), "a", "a", "string", true)]
#[case::other_kind(json!({"match_mapping_type": "string"}), "a", "a", "long", false)]
#[case::any_kind(json!({"match_mapping_type": "*"}), "a", "a", "object", true)]
#[case::regex_whole_name(json!({"match_pattern": "regex", "match": "num_\\d+"}), "num_12", "num_12", "long", true)]
#[case::regex_not_a_prefix(json!({"match_pattern": "regex", "match": "num_\\d"}), "num_12", "num_12", "long", false)]
fn fields_are_matched_by_name_path_and_type(
    #[case] selectors: Value,
    #[case] path: &str,
    #[case] name: &str,
    #[case] kind: &str,
    #[case] matched: bool,
) {
    let mut conf = selectors;
    conf["mapping"] = json!({});

    assert_eq!(one(&conf).matches(path, name, kind), matched);
}

#[test]
fn placeholders_are_replaced_and_the_type_defaults_to_the_detected_one() {
    let template = one(&json!({"match": "*", "mapping": {
        "copy_to": "all_{name}", "fields": {"{name}_raw": {"type": "{dynamic_type}"}}, "analyzer": "{dynamicType}",
    }}));

    assert_eq!(
        Value::Object(template.mapping_for("title", "text")),
        json!({
            "type": "text", "copy_to": "all_title", "fields": {"title_raw": {"type": "text"}}, "analyzer": "text",
        })
    );
}

#[test]
fn a_template_without_selectors_is_shown_in_javas_hash_order() {
    let given = json!([{"t": {"mapping": {"type": "keyword", "index": false}, "unmatch": "b", "path_unmatch": "c"}}]);

    assert_eq!(
        parse(&given).expect_err("refused").reason,
        "template must have match, path_match or match_mapping_type set {unmatch=b, mapping={index=false, type=keyword}, path_unmatch=c}"
    );
}
