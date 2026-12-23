use rstest::rstest;
use serde_json::{Value, json};

use crate::mapping::Mappings;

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
