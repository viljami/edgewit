//! What a `match_only_text` takes of the parameters of `text`, and that neither type becomes the other.

use rstest::rstest;
use serde_json::{Value, json};

use crate::mapping::{MappingUpdate, Mappings};

fn field(kind: &str, params: &Value) -> Value {
    let mut field = json!({ "type": kind });
    let params = params.as_object().unwrap().clone();
    field.as_object_mut().unwrap().extend(params);
    json!({"properties": {"m": field}})
}

#[rstest]
#[case::nothing(json!({}), json!({}))]
#[case::what_holds_anyway(json!({"norms": false, "index_phrases": "false", "index_prefixes": null, "index_options": "docs"}), json!({}))]
#[case::doc_values(json!({"doc_values": true}), json!({}))]
#[case::of_text(json!({"analyzer": "english", "index": false}), json!({"analyzer": "english", "index": false}))]
#[case::multi_field(json!({"fields": {"k": {"type": "keyword"}}}), json!({"fields": {"k": {"type": "keyword"}}}))]
fn parameters_of_text_that_fit_are_kept(#[case] params: Value, #[case] shown: Value) {
    let mappings = Mappings::parse(&field("match_only_text", &params)).unwrap();
    assert_eq!(mappings.render(), field("match_only_text", &shown));
}

#[rstest]
#[case::norms(json!({"norms": true}), "Norms cannot be enabled on for match_only_text field")]
#[case::norms_as_text(json!({"norms": "true"}), "Norms cannot be enabled on for match_only_text field")]
#[case::phrases(json!({"index_phrases": true}), "Index phrases cannot be enabled on for match_only_text field. Use text field instead")]
#[case::prefixes(json!({"index_prefixes": {}}), "Index prefixes cannot be enabled on for match_only_text field. Use text field instead")]
#[case::options(json!({"index_options": "freqs"}), "Unknown value [freqs] for field [index_options] - accepted values are [docs]")]
#[case::ignore_above(json!({"ignore_above": 3}), "unknown parameter [ignore_above] on mapper [m] of type [match_only_text]")]
#[case::unknown(json!({"foo": 1}), "unknown parameter [foo] on mapper [m] of type [match_only_text]")]
fn parameters_that_the_type_leaves_out_are_refused(#[case] params: Value, #[case] reason: &str) {
    let error = Mappings::parse(&field("match_only_text", &params)).unwrap_err();
    assert_eq!(error.reason, reason);
}

#[rstest]
#[case::same("match_only_text", "match_only_text", None)]
#[case::to_text(
    "match_only_text",
    "text",
    Some("mapper [m] cannot be changed from type [match_only_text] to [text]")
)]
#[case::from_text(
    "text",
    "match_only_text",
    Some("mapper [m] cannot be changed from type [text] to [match_only_text]")
)]
fn the_type_does_not_change(#[case] from: &str, #[case] to: &str, #[case] reason: Option<&str>) {
    let mut mappings = Mappings::parse(&field(from, &json!({}))).unwrap();
    let update = MappingUpdate::parse(&field(to, &json!({}))).unwrap();
    let merged = mappings.merge(&update).map_err(|error| error.reason);
    assert_eq!(merged.err().as_deref(), reason);
}
