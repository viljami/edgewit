use rstest::rstest;
use serde_json::{Value, json};

use crate::{error::told::told, mapping::Mappings};

fn mapped(field: &Value) -> Result<Mappings, String> {
    let mappings = json!({"properties": {"h": field}});
    Mappings::parse(&mappings).map_err(|error| told(&error))
}

/// `GET` shows what is not the default.
#[rstest]
#[case::plain(json!({}), json!({}))]
#[case::precision(json!({"precision": 4}), json!({"precision": 4}))]
#[case::text(json!({"precision": "18"}), json!({"precision": 18}))]
#[case::point_zero(json!({"precision": 5.0}), json!({"precision": 5}))]
#[case::default(json!({"precision": 14}), json!({}))]
#[case::defaults(json!({"index": false, "store": "false", "doc_values": true}), json!({}))]
#[case::passed_over(json!({"boost": null, "similarity": "x", "index_options": 5}), json!({}))]
#[case::shared(json!({"meta": {"a": "b"}, "copy_to": "x"}), json!({"meta": {"a": "b"}, "copy_to": ["x"]}))]
#[case::multi(json!({"fields": {"k": {"type": "keyword"}}}), json!({"fields": {"k": {"type": "keyword"}}}))]
fn definitions_are_shown(#[case] mut field: Value, #[case] mut expected: Value) {
    field["type"] = "hll".into();
    expected["type"] = "hll".into();
    let mappings = mapped(&field).unwrap();
    assert_eq!(mappings.render()["properties"]["h"], expected);
    assert!(!mappings.is_indexed("h"));
    assert!(mappings.has_doc_values("h"));
}

#[rstest]
#[case::rough(json!({"precision": 3}), "precision must be between 4 and 18, got: 3")]
#[case::fine(json!({"precision": 19}), "precision must be between 4 and 18, got: 19")]
#[case::negative(json!({"precision": -4}), "precision must be between 4 and 18, got: -4")]
#[case::fraction(json!({"precision": 12.7}), "12.7 is not an integer value")]
#[case::letter(json!({"precision": "x"}), r#"For input string: "x""#)]
#[case::large(json!({"precision": 99_999_999_999_u64}), "integer overflow")]
#[case::null(json!({"precision": null}), "[precision] on mapper [h] of type [hll] must not have a [null] value")]
#[case::null_index(json!({"index": null}), "[index] on mapper [h] of type [hll] must not have a [null] value")]
#[case::null_store(json!({"store": null}), "[store] on mapper [h] of type [hll] must not have a [null] value")]
#[case::null_column(json!({"doc_values": null}), "[doc_values] on mapper [h] of type [hll] must not have a [null] value")]
#[case::indexed(json!({"index": true}), "Cannot set [index] on field of type [hll]")]
#[case::stored(json!({"store": true, "doc_values": false}), "Cannot set [store] on field of type [hll]")]
#[case::no_column(json!({"doc_values": false}), "Cannot disable [doc_values] on field of type [hll]")]
#[case::unknown(json!({"null_value": "x"}), "unknown parameter [null_value] on mapper [h] of type [hll]")]
#[case::malformed(json!({"ignore_malformed": true}), "unknown parameter [ignore_malformed] on mapper [h] of type [hll]")]
fn definitions_are_refused(#[case] mut field: Value, #[case] why: &str) {
    field["type"] = "hll".into();
    let refused = mapped(&field).unwrap_err();
    assert!(refused.contains(why), "{refused}");
}

/// What OpenSearch says of a change of the type or of the precision.
#[rstest]
#[case::same(json!({"type": "hll", "precision": 4}), None)]
#[case::precision(json!({"type": "hll"}), Some("Mapper for [h] conflicts with existing mapper:\n\tCannot update parameter [precision] from [4] to [14]"))]
#[case::another_type(json!({"type": "keyword"}), Some("mapper [h] cannot be changed from type [hll] to [keyword]"))]
#[case::binary(json!({"type": "binary"}), Some("mapper [h] cannot be changed from type [hll] to [binary]"))]
fn definitions_change(#[case] field: Value, #[case] why: Option<&str>) {
    let given = json!({"type": "hll", "precision": 4, "meta": {"a": "b"}});
    let mut mappings = mapped(&given).unwrap();
    let update = json!({"properties": {"h": field}});
    let update = crate::mapping::MappingUpdate::parse(&update).unwrap();
    let changed = mappings.merge(&update).map_err(|error| error.reason);
    assert_eq!(changed.err().as_deref(), why);
    if why.is_none() {
        assert_eq!(
            mappings.render()["properties"]["h"],
            field,
            "without the `meta`"
        );
    }
}
