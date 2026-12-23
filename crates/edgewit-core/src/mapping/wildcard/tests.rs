//! The parameters of the types that keep some of theirs as options (`wildcard`, `binary`, `flat_object`), and what an
//! update may change of them.

use rstest::rstest;
use serde_json::{Value, json};

use crate::mapping::{MappingUpdate, Mappings};

fn field(definition: &Value) -> Value {
    json!({"properties": {"w": definition}})
}

#[rstest]
#[case::nothing(json!({}), json!({"doc_values": true}))]
#[case::no_doc_values(json!({"doc_values": false}), json!({"doc_values": false}))]
#[case::ignore_above(json!({"ignore_above": 3}), json!({"doc_values": true, "ignore_above": 3}))]
#[case::normalizer(json!({"normalizer": "lowercase"}), json!({"doc_values": true, "normalizer": "lowercase"}))]
#[case::without_meaning(json!({"index": false, "store": true}), json!({"doc_values": true}))]
fn parameters_are_shown_as_opensearch_does(#[case] params: Value, #[case] shown: Value) {
    let field = |params: &Value| {
        let mut definition = json!({"type": "wildcard"});
        let params = params.as_object().unwrap().clone();
        definition.as_object_mut().unwrap().extend(params);
        field(&definition)
    };
    let mappings = Mappings::parse(&field(&params)).unwrap();
    assert_eq!(mappings.render(), field(&shown));
    assert!(mappings.is_indexed("w"));
}

#[rstest]
#[case::norms(json!({"type": "wildcard", "norms": false}), "[norms] on mapper [w] of type [wildcard]")]
#[case::no_boolean(json!({"type": "wildcard", "index": "x"}), "[index] on mapper [w] of type [wildcard]")]
#[case::of_bytes(json!({"type": "binary", "norms": false}), "[norms] on mapper [w] of type [binary]")]
fn other_parameters_are_refused(#[case] definition: Value, #[case] which: &str) {
    let error = Mappings::parse(&field(&definition)).unwrap_err();
    assert_eq!(error.reason, format!("unknown parameter {which}"));
}

fn updated(from: &Value, to: &Value) -> Option<String> {
    let mut mappings = Mappings::parse(&field(from)).unwrap();
    let update = MappingUpdate::parse(&field(to)).unwrap();
    mappings.merge(&update).err().map(|error| error.reason)
}

#[rstest]
#[case::wildcard(json!({"type": "wildcard"}), json!({"type": "wildcard", "ignore_above": 9}))]
#[case::keyword(json!({"type": "keyword"}), json!({"type": "keyword"}))]
#[case::binary(json!({"type": "binary", "store": true}), json!({"type": "binary", "store": true}))]
#[case::flat_object(json!({"type": "flat_object", "index": false}), json!({"type": "flat_object", "index": false}))]
fn the_same_field_again_is_accepted(#[case] from: Value, #[case] to: Value) {
    assert_eq!(updated(&from, &to), None);
}

#[rstest]
#[case::to_keyword(json!({"type": "wildcard"}), json!({"type": "keyword"}), "mapper [w] cannot be changed from type [wildcard] to [keyword]")]
#[case::from_keyword(json!({"type": "keyword"}), json!({"type": "wildcard"}), "mapper [w] cannot be changed from type [keyword] to [wildcard]")]
#[case::to_binary(json!({"type": "keyword"}), json!({"type": "binary"}), "mapper [w] cannot be changed from type [keyword] to [binary]")]
#[case::from_binary(json!({"type": "binary"}), json!({"type": "long"}), "mapper [w] cannot be changed from type [binary] to [long]")]
#[case::to_flat_object(json!({"type": "long"}), json!({"type": "flat_object"}), "mapper [w] cannot be changed from type [long] to [flat_object]")]
#[case::doc_values(
    json!({"type": "wildcard"}),
    json!({"type": "wildcard", "doc_values": false}),
    "Mapper for [w] conflicts with existing mapper:\n\tCannot update parameter [doc_values] from [true] to [false]"
)]
#[case::store(
    json!({"type": "binary", "doc_values": true}),
    json!({"type": "binary", "store": true}),
    "Mapper for [w] conflicts with existing mapper:\n\tCannot update parameter [store] from [false] to [true]\n\t\
     Cannot update parameter [doc_values] from [true] to [false]"
)]
#[case::flat_index(
    json!({"type": "flat_object"}),
    json!({"type": "flat_object", "index": false}),
    "Mapper for [w] conflicts with existing mapping:\n[mapper [w] has different [index] values, mapper [w] has \
     different [index_options] values]"
)]
fn what_an_update_would_change_is_refused(
    #[case] from: Value,
    #[case] to: Value,
    #[case] reason: &str,
) {
    assert_eq!(updated(&from, &to).as_deref(), Some(reason));
}
