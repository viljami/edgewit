use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{
    mapping::MappingUpdate,
    similarity::{Formula, Length},
};

/// By `formula`, with every text as long as one word.
fn weighed(formula: Formula) -> Weighing {
    Weighing {
        formula,
        length: Length::One,
    }
}

/// The field `f` with `parameters` as `GET` shows it, without its type, or why it is refused.
fn shown(kind: &str, parameters: &Value) -> Result<Value, String> {
    let mappings = parsed(kind, parameters)?;
    let mut field = mappings.render()["properties"]["f"].clone();
    field.as_object_mut().unwrap().remove("type");
    Ok(field)
}

fn parsed(kind: &str, parameters: &Value) -> Result<Mappings, String> {
    let mut field = parameters.clone();
    field["type"] = kind.into();
    Mappings::parse(&json!({"properties": {"f": field}})).map_err(|error| error.reason)
}

/// The compat tests compare the rest with OpenSearch; it takes these.
#[rstest]
#[case::counts("keyword", json!({"index_options": "freqs"}), "[index_options] of [freqs] on field [f] is not supported by Edgewit")]
#[case::endless("text", json!({"boost": "Infinity"}), "[boost] of [Infinity] on field [f] is not supported by Edgewit")]
#[case::rare_words("text", json!({"fielddata_frequency_filter": {"min": 2}}), "[fielddata_frequency_filter] of [{\"min\":2}] on field [f] is not supported by Edgewit")]
fn only_opensearch_has(#[case] kind: &str, #[case] parameters: Value, #[case] reason: &str) {
    assert_eq!(shown(kind, &parameters), Err(reason.to_owned()));
}

#[rstest]
#[case::nothing(json!({}))]
#[case::nulls(json!({"min": null, "min_segment_size": null}))]
#[case::texts(json!({"min": "0", "max": 2_147_483_647, "min_segment_size": "0"}))]
fn a_filter_that_leaves_out_nothing(#[case] filter: Value) {
    let parameters = json!({"fielddata_frequency_filter": filter});
    assert_eq!(shown("text", &parameters), Ok(json!({})));
}

#[rstest]
#[case::not_an_object(json!("x"), "[fielddata_frequency_filter] on field [f] must be an object, got [x]")]
#[case::unknown(json!({"x": 1}), "Mapping definition for [f] has unsupported parameters:  [x : 1]")]
#[case::text(json!({"max": "x"}), "For input string: \"x\"")]
#[case::fraction(json!({"min_segment_size": 1.5}), "1.5 is not an integer value")]
fn a_filter_is_checked(#[case] filter: Value, #[case] reason: &str) {
    let parameters = json!({"fielddata_frequency_filter": filter});
    assert_eq!(shown("text", &parameters), Err(reason.to_owned()));
}

#[rstest]
#[case::all(json!({}), true, false, Weighing::default(), 1.0)]
#[case::docs(json!({"index_options": "docs"}), false, true, Weighing::default(), 1.0)]
#[case::freqs(json!({"index_options": "freqs"}), false, false, Weighing::default(), 1.0)]
#[case::offsets(json!({"index_options": "offsets"}), true, false, Weighing::default(), 1.0)]
#[case::any_length(json!({"norms": false}), true, false, weighed(Formula::default()), 1.0)]
#[case::boost(json!({"similarity": "boolean", "norms": false, "boost": "1.1"}), true, false, weighed(Formula::Boost), 1.1)]
fn what_a_field_keeps_and_weighs(
    #[case] parameters: Value,
    #[case] places: bool,
    #[case] once: bool,
    #[case] weighing: Weighing,
    #[case] boost: f32,
) {
    let mappings = parsed("text", &parameters).unwrap();
    assert_eq!(mappings.has_positions("f"), places);
    assert_eq!(mappings.keeps_words_once("f"), once);
    assert_eq!(mappings.weighing("f"), weighing);
    assert_eq!(mappings.boost("f").to_bits(), boost.to_bits());
    assert!(!mappings.keeps_pairs("f"));
    assert!(!mappings.has_fielddata("f"));
    assert_eq!(mappings.keeps_starts("f"), None);
}

/// Pairs are weighed as the words are; starts have no lengths.
#[test]
fn pairs_and_starts_of_a_field() {
    let given =
        json!({"index_phrases": true, "index_prefixes": {"max_chars": 4}, "fielddata": true});
    let mappings = parsed("text", &given).unwrap();
    assert!(mappings.keeps_pairs("f"));
    assert!(mappings.has_fielddata("f"));
    assert_eq!(mappings.keeps_starts("f"), Some(Lengths { min: 2, max: 4 }));
    assert_eq!(mappings.weighing("f._index_phrase"), Weighing::default());
    assert_eq!(
        mappings.weighing("f._index_prefix"),
        weighed(Formula::default())
    );

    let given = json!({"index_prefixes": {}, "similarity": "boolean"});
    let constant = parsed("text", &given).unwrap();
    assert_eq!(
        constant.weighing("f._index_prefix"),
        weighed(Formula::Boost)
    );
}

/// The places of `match_only_text` are read from the documents.
#[test]
fn match_only_text_has_places() {
    assert!(
        parsed("match_only_text", &json!({}))
            .unwrap()
            .has_positions("f")
    );
}

/// An update may turn `norms` off and not on, and takes the place of `boost` and `fielddata`.
#[rstest]
#[case::norms_off(json!({}), json!({"norms": false}), None)]
#[case::norms_on(json!({"norms": false}), json!({}), Some("[norms] from [false] to [true]"))]
#[case::lengths(json!({"index_prefixes": {}}), json!({"index_prefixes": {"min_chars": 1}}), Some("[index_prefixes] from [{ min_chars=2, max_chars=5 }] to [{ min_chars=1, max_chars=5 }]"))]
#[case::weight(json!({"boost": 2, "fielddata": true}), json!({}), None)]
fn updates(#[case] from: Value, #[case] to: Value, #[case] conflict: Option<&str>) {
    let mut mappings = parsed("text", &from).unwrap();
    let mut field = to.clone();
    field["type"] = "text".into();
    let update = MappingUpdate::parse(&json!({"properties": {"f": field}})).unwrap();
    let refused = mappings.merge(&update).err().map(|error| error.reason);
    let expected = conflict.map(|change| {
        format!(
            "Mapper for [f] conflicts with existing mapper:\n\tCannot update parameter {change}"
        )
    });
    assert_eq!(refused, expected);
    let kept = if conflict.is_some() { from } else { field };
    let shown = mappings.render()["properties"]["f"].clone();
    for (param, value) in kept.as_object().unwrap() {
        if !value.is_object() {
            assert_eq!(&shown[param], value, "{param}");
        }
    }
    assert!(!mappings.has_fielddata("f"));
}

/// Only words have these; the types without them say so, or forget what OpenSearch forgets.
#[rstest]
#[case::keyword_phrases("keyword", json!({"index_phrases": true}), Err("unknown parameter [index_phrases] on mapper [f] of type [keyword]"))]
#[case::keyword_prefixes("keyword", json!({"index_prefixes": {}}), Err("unknown parameter [index_prefixes] on mapper [f] of type [keyword]"))]
#[case::keyword_fielddata("keyword", json!({"fielddata": true}), Err("unknown parameter [fielddata] on mapper [f] of type [keyword]"))]
#[case::keyword_filter("keyword", json!({"fielddata_frequency_filter": {}}), Err("unknown parameter [fielddata_frequency_filter] on mapper [f] of type [keyword]"))]
#[case::keyword_vectors("keyword", json!({"term_vector": "yes"}), Err("unknown parameter [term_vector] on mapper [f] of type [keyword]"))]
#[case::number_norms("long", json!({"norms": false}), Err("unknown parameter [norms] on mapper [f] of type [long]"))]
#[case::keyword_norms("keyword", json!({"norms": true}), Ok(json!({"norms": true})))]
#[case::keyword_no_norms("keyword", json!({"norms": false}), Ok(json!({})))]
#[case::vectors("text", json!({"term_vector": "with_offsets"}), Ok(json!({"term_vector": "with_offsets"})))]
#[case::no_vectors("text", json!({"term_vector": "no"}), Ok(json!({})))]
#[case::null_vectors("text", json!({"term_vector": null}), Err("[term_vector] on mapper [f] of type [text] must not have a [null] value"))]
#[case::classic("text", json!({"similarity": "classic"}), Err("The [classic] similarity may not be used anymore. Please use the [BM25] similarity or build a custom [scripted] similarity instead."))]
#[case::lines_norms("match_only_text", json!({"norms": true}), Err("Norms cannot be enabled on for match_only_text field"))]
#[case::lines_no_norms("match_only_text", json!({"norms": "false"}), Ok(json!({})))]
#[case::one_length("text", json!({"index_prefixes": {"min_chars": 5}}), Ok(json!({"index_prefixes": {"min_chars": 5, "max_chars": 5}})))]
#[case::no_length("text", json!({"index_prefixes": {"min_chars": 6}}), Err("min_chars [6] must be less than max_chars [5]"))]
fn values(#[case] kind: &str, #[case] parameters: Value, #[case] expected: Result<Value, &str>) {
    let expected = expected.map_err(str::to_owned);
    assert_eq!(shown(kind, &parameters), expected);
}

/// The conflicts of an update that leaves out all of `parameters`, by the names of the parameters.
#[rstest]
#[case::text("text", json!({"store": true, "index_options": "docs", "norms": false, "term_vector": "yes", "similarity": "boolean", "index_prefixes": {}}), &["store", "index_options", "norms", "term_vector", "similarity", "index_prefixes"])]
#[case::lines("match_only_text", json!({"store": true, "term_vector": "yes", "similarity": "boolean"}), &["store", "term_vector", "similarity"])]
#[case::keyword("keyword", json!({"store": true, "norms": true, "similarity": "boolean"}), &["store", "similarity"])]
#[case::number("long", json!({"store": true}), &["store"])]
fn what_an_update_cannot_leave_out(
    #[case] kind: &str,
    #[case] parameters: Value,
    #[case] conflicts: &[&str],
) {
    let mut mappings = parsed(kind, &parameters).unwrap();
    let update = MappingUpdate::parse(&json!({"properties": {"f": {"type": kind}}})).unwrap();
    let reason = mappings.merge(&update).unwrap_err().reason;
    let named: Vec<&str> = reason
        .split("Cannot update parameter [")
        .skip(1)
        .filter_map(|rest| rest.split(']').next())
        .collect();
    assert_eq!(named, conflicts);
}
