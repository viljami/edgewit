use rstest::rstest;
use serde_json::{Value, json};

use crate::mapping::{MappingUpdate, Mappings};

fn refused(field: &Value) -> String {
    let error = Mappings::parse(&json!({"properties": {"f": field}})).unwrap_err();
    error.reason
}

/// What OpenSearch takes and Edgewit does not have is refused by name.
#[rstest]
#[case::similarity(json!({"type": "text", "similarity": "boolean"}), "[similarity] of [boolean] on field [f] is not supported by Edgewit")]
#[case::text_words(json!({"type": "text", "index_options": "docs"}), "[index_options] of [docs] on field [f] is not supported by Edgewit")]
#[case::text_counts(json!({"type": "text", "index_options": "freqs"}), "[index_options] of [freqs] on field [f] is not supported by Edgewit")]
#[case::keyword_counts(json!({"type": "keyword", "index_options": "freqs"}), "[index_options] of [freqs] on field [f] is not supported by Edgewit")]
#[case::altitude(json!({"type": "geo_point", "ignore_z_value": false}), "[ignore_z_value] of [false] on field [f] is not supported by Edgewit")]
#[case::boost(json!({"type": "date", "boost": 2}), "[boost] of [2] on field [f] is not supported by Edgewit")]
fn what_only_opensearch_has(#[case] field: Value, #[case] reason: &str) {
    assert_eq!(refused(&field), reason);
}

#[rstest]
#[case::copy_to(json!({"type": "long", "copy_to": null}), "[copy_to] on mapper [f] of type [long] must not have a [null] value")]
#[case::boost(json!({"type": "text", "boost": null}), "[boost] on mapper [f] of type [text] must not have a [null] value")]
#[case::options(json!({"type": "keyword", "index_options": null}), "[index_options] on mapper [f] of type [keyword] must not have a [null] value")]
#[case::point(json!({"type": "geo_point", "copy_to": null}), "[copy_to] must not have a [null] value")]
#[case::shape(json!({"type": "geo_shape", "store": null}), "[store] must not have a [null] value")]
#[case::text_in_meta(json!({"type": "long", "meta": {"a": null}}), "[meta] values can't be null (field [f])")]
fn nulls(#[case] field: Value, #[case] reason: &str) {
    assert_eq!(refused(&field), reason);
}

/// The Java class of a value is in the error for it.
#[rstest]
#[case::flag(json!(true), "Boolean[true]")]
#[case::fraction(json!(1.5), "Double[1.5]")]
#[case::whole(json!(1), "Integer[1]")]
#[case::long(json!(3_000_000_000_u32), "Long[3000000000]")]
#[case::unsigned(json!(u64::MAX), "BigInteger[18446744073709551615]")]
#[case::list(json!([1]), "ArrayList[[1]]")]
#[case::object(json!({"b": 1}), "LinkedHashMap[{b=1}]")]
fn meta_takes_texts(#[case] value: Value, #[case] shown: &str) {
    let reason = refused(&json!({"type": "long", "meta": {"a": value}}));
    assert_eq!(
        reason,
        format!("[meta] values can only be strings, but got {shown} for field [f]")
    );
}

/// Each parameter, on a type that has it and on one that does not.
#[rstest]
#[case::flag(json!({"type": "long", "coerce": "false"}), json!({"type": "long", "coerce": false}))]
#[case::skip_list(json!({"type": "date", "skip_list": true}), json!({"type": "date", "skip_list": true}))]
#[case::skip_list_of_numbers(json!({"type": "long", "skip_list": true}), json!({"type": "long", "skip_list": true}))]
#[case::no_skip_list(json!({"type": "date_nanos", "skip_list": false}), json!({"type": "date_nanos"}))]
#[case::ordinals(json!({"type": "keyword", "eager_global_ordinals": true}), json!({"type": "keyword", "eager_global_ordinals": true}))]
#[case::scores(json!({"type": "keyword", "similarity": "BM25"}), json!({"type": "keyword", "similarity": "BM25"}))]
#[case::no_scores(json!({"type": "text", "similarity": null}), json!({"type": "text"}))]
#[case::scores_of_a_number(json!({"type": "long", "similarity": "nope"}), json!({"type": "long"}))]
#[case::positions(json!({"type": "text", "index_options": "positions"}), json!({"type": "text"}))]
#[case::offsets(json!({"type": "text", "index_options": "offsets"}), json!({"type": "text", "index_options": "offsets"}))]
#[case::documents(json!({"type": "keyword", "index_options": "docs"}), json!({"type": "keyword"}))]
#[case::options_of_a_number(json!({"type": "long", "index_options": "nope"}), json!({"type": "long"}))]
#[case::weight(json!({"type": "boolean", "boost": "1.0"}), json!({"type": "boolean"}))]
#[case::weight_of_a_number(json!({"type": "long", "boost": 2}), json!({"type": "long"}))]
#[case::null_flag(json!({"type": "boolean", "null_value": "true"}), json!({"type": "boolean", "null_value": true}))]
#[case::null_point(json!({"type": "geo_point", "null_value": "1,2"}), json!({"type": "geo_point", "null_value": {"lat": 1.0, "lon": 2.0}}))]
#[case::null_date(json!({"type": "date", "null_value": 5}), json!({"type": "date", "null_value": "5"}))]
#[case::altitude(json!({"type": "geo_point", "ignore_z_value": "true"}), json!({"type": "geo_point", "ignore_z_value": true}))]
#[case::no_meta(json!({"type": "ip", "meta": {}}), json!({"type": "ip"}))]
#[case::meta(json!({"type": "ip", "meta": {"a": "b"}}), json!({"type": "ip", "meta": {"a": "b"}}))]
fn what_is_shown(#[case] field: Value, #[case] shown: Value) {
    let mappings = Mappings::parse(&json!({"properties": {"f": field}})).unwrap();
    assert_eq!(mappings.render()["properties"]["f"], shown);
}

#[rstest]
#[case::text_skip_list(json!({"type": "text", "skip_list": true}), "unknown parameter [skip_list] on mapper [f] of type [text]")]
#[case::number_ordinals(json!({"type": "long", "eager_global_ordinals": true}), "unknown parameter [eager_global_ordinals] on mapper [f] of type [long]")]
#[case::text_null(json!({"type": "text", "null_value": "x"}), "unknown parameter [null_value] on mapper [f] of type [text]")]
#[case::keyword_coerce(json!({"type": "keyword", "coerce": true}), "unknown parameter [coerce] on mapper [f] of type [keyword]")]
#[case::match_only(json!({"type": "match_only_text", "index_options": "positions"}), "Unknown value [positions] for field [index_options] - accepted values are [docs]")]
#[case::null_coerce(json!({"type": "long", "coerce": null}), "[coerce] on mapper [f] of type [long] must not have a [null] value")]
#[case::null_skip_list(json!({"type": "long", "skip_list": null}), "[skip_list] on mapper [f] of type [long] must not have a [null] value")]
#[case::scores(json!({"type": "text", "similarity": "nope"}), "Unknown Similarity type [nope] for field [f]")]
#[case::options(json!({"type": "keyword", "index_options": "positions"}), "Unknown value [positions] for field [index_options] - accepted values are [docs, freqs]")]
#[case::text_options(json!({"type": "text", "index_options": "x"}), "Unknown value [x] for field [index_options] - accepted values are [positions, docs, freqs, offsets]")]
#[case::keyword_offsets(json!({"type": "keyword", "index_options": "offsets"}), "Unknown value [offsets] for field [index_options] - accepted values are [docs, freqs]")]
#[case::weight(json!({"type": "boolean", "boost": "x"}), "For input string: \"x\"")]
fn what_a_type_does_not_have(#[case] field: Value, #[case] reason: &str) {
    assert_eq!(refused(&field), reason);
}

fn updated(from: &Value, to: &Value) -> Result<Value, String> {
    let mut mappings = Mappings::parse(&json!({"properties": {"f": from}})).unwrap();
    let update = MappingUpdate::parse(&json!({"properties": {"f": to}})).unwrap();
    let merged = mappings.merge(&update).map_err(|error| error.reason);
    merged.map(|()| mappings.render()["properties"]["f"].clone())
}

/// What an update does not mention is gone, but for what the type keeps.
#[test]
fn updates_take_the_place_of_what_was_given() {
    let from = json!({"type": "keyword", "ignore_above": 9, "copy_to": "x", "meta": {"a": "b"}, "similarity": "BM25"});
    let to = json!({"type": "keyword", "ignore_above": 9, "meta": {"c": "d"}});

    assert_eq!(updated(&from, &to), Ok(to));
}

#[rstest]
#[case::another(json!({"type": "double", "null_value": 1}), json!({"type": "double", "null_value": 1.5}), "[null_value] from [1.0] to [1.5]")]
#[case::whole(json!({"type": "long"}), json!({"type": "long", "null_value": 7}), "[null_value] from [null] to [7]")]
#[case::skip_list(json!({"type": "date"}), json!({"type": "date", "skip_list": true}), "[skip_list] from [false] to [true]")]
fn what_an_update_cannot_change(#[case] from: Value, #[case] to: Value, #[case] change: &str) {
    let reason = updated(&from, &to).unwrap_err();
    assert_eq!(
        reason,
        format!(
            "Mapper for [f] conflicts with existing mapper:\n\tCannot update parameter {change}"
        )
    );
}

#[test]
fn a_point_takes_another_null_value() {
    let to = json!({"type": "geo_point", "null_value": {"lat": 3.0, "lon": 4.0}});
    let from = json!({"type": "geo_point", "null_value": "1,2"});
    assert_eq!(updated(&from, &to), Ok(to));
}
