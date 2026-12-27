//! The answers are those of OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::{Value, json};

use super::Training;
use crate::{
    create_body::CreateBody,
    fields,
    vector::{DataType, Space},
};

/// A request with `more`; what is null there is left out.
fn body(more: &Value) -> Value {
    let mut body = json!({"training_index": "train", "training_field": "v", "dimension": 4, "method": {"name": "ivf"}});
    let fields = body.as_object_mut().unwrap();
    for (name, value) in more.as_object().unwrap() {
        if value.is_null() {
            fields.remove(name);
        } else {
            fields.insert(name.clone(), value.clone());
        }
    }
    body
}

fn read(more: &Value) -> Training {
    Training::read(&body(more)).unwrap()
}

#[rstest]
#[case::unknown(json!({"x": 1}), "Unable to parse token. \"x\" is not a valid parameter.")]
#[case::no_dimension(json!({"dimension": null}), "Request did not set \"dimension.")]
#[case::unset_dimension(json!({"dimension": -1}), "Request did not set \"dimension.")]
#[case::no_index(json!({"training_index": null}), "Request did not set \"training_index.")]
#[case::no_field(json!({"training_field": null}), "Request did not set \"training_field.")]
#[case::text(
    json!({"dimension": "x"}),
    "Value [x] of [dimension] is not a whole number that an integer holds"
)]
#[case::no_method(
    json!({"method": null}),
    "At least \"[method]\", \"[mode]\" or \"[compression_level]\" needs to be set"
)]
#[case::method(json!({"method": {"name": "nope"}}), "Invalid method name: nope")]
#[case::commas(json!({"description": "a,b"}), "Model description cannot contain any commas: ','")]
#[case::mode_of_bytes(
    json!({"data_type": "byte", "mode": "on_disk"}),
    "When \"[mode]\" or \"[compression_level]\" is set, \"[data_type]\" must be set to \"[float]\""
)]
#[case::level_of_bytes(
    json!({"data_type": "byte", "compression_level": "2x"}),
    "When \"[mode]\" or \"[compression_level]\" is set, \"[data_type]\" must be set to \"[float]\""
)]
#[case::mode(json!({"mode": "x"}), "Invalid mode: \"[x]\"")]
#[case::level(json!({"compression_level": "3x"}), "Invalid compression level: \"[3x]\"")]
#[case::spaces(
    json!({"space_type": "l2", "method": {"name": "ivf", "space_type": "innerproduct"}}),
    "Cannot specify conflicting space types: \"[innerproduct]\" \"[l2]\""
)]
#[case::no_vectors(
    json!({"max_training_vector_count": 0}),
    "Maximum vector count 0 is invalid. Maximum vector count must be greater than 0"
)]
#[case::empty_page(json!({"search_size": 0}), "Search size 0 is invalid. Search size must be between 0 and 10,000")]
#[case::large_page(
    json!({"search_size": 10_001}),
    "Search size 10001 is invalid. Search size must be between 0 and 10,000"
)]
#[case::lucene(
    json!({"method": {"name": "ivf", "engine": "lucene"}}),
    "Validation Failed: 1: Cannot use \"lucene\" engine from training context;"
)]
#[case::own_lucene(
    json!({"engine": "lucene"}),
    "Validation Failed: 1: Cannot use \"lucene\" engine from training context;"
)]
#[case::engine(json!({"engine": "x"}), "Invalid engine type: x")]
#[case::engines(
    json!({"engine": "lucene", "method": {"name": "ivf", "engine": "faiss"}}),
    "Validation Failed: 1: Cannot specify conflicting engines: [faiss] and [lucene];"
)]
fn what_cannot_be_read_is_refused(#[case] more: Value, #[case] why: &str) {
    assert_eq!(Training::read(&body(&more)).unwrap_err().reason, why);
}

#[test]
fn a_body_is_an_object() {
    let refused = Training::read(&json!([])).unwrap_err();
    assert_eq!(refused.reason, "the body is not an object");
}

#[test]
fn a_request_says_what_the_vectors_are() {
    let plain = read(&json!({}));
    assert_eq!((plain.index.as_str(), plain.field.as_str()), ("train", "v"));
    assert_eq!((plain.most, plain.on_disk), (u64::MAX, None));
    assert_eq!(plain.vectors.dimension, 4);
    assert_eq!(plain.vectors.data_type, DataType::Float);
    assert_eq!(plain.vectors.space, Space::L2);

    let full = read(&json!({
        "dimension": "8", "engine": "faiss", "space_type": "innerproduct", "search_size": 10_000,
        "max_training_vector_count": 1, "mode": "ON_DISK", "description": "d",
    }));
    assert_eq!(full.vectors.dimension, 8);
    assert_eq!(full.vectors.space, Space::InnerProduct);
    assert_eq!((full.most, full.on_disk), (1, Some(true)));
    assert_eq!(full.description, "d");

    let same = json!({"space_type": "l2", "method": {"name": "ivf", "engine": "faiss", "space_type": "l2"}, "engine": "faiss"});
    assert_eq!(read(&same).vectors.space, Space::L2);
    let unset = json!({"space_type": "undefined", "engine": "undefined", "mode": "", "compression_level": ""});
    assert_eq!(read(&unset), plain);
    assert_eq!(
        read(&json!({"space_type": "", "engine": "", "search_size": 1})),
        plain
    );
    assert_eq!(read(&json!({"mode": "in_memory"})).on_disk, Some(false));
    let tuned = json!({"method": null, "compression_level": "16x"});
    assert_eq!(read(&tuned).definition.level, Some("16x"));
}

const DIMENSIONS: &str = "Field \"v\" has dimension 4, which is different from dimension specified in the training request: 5";
const BYTES: &str = "Field \"v\" has data type float, which is different from data type used in the training request: byte";

#[rstest]
#[case::right(json!({}), &[])]
#[case::no_field(json!({"training_field": "z"}), &["Field \"z\" does not exist."])]
#[case::other_field(json!({"training_field": "t"}), &["Field \"t\" is not of type knn_vector."])]
#[case::untrained(json!({"training_field": "m"}), &["Model ID 'none' is not created."])]
#[case::dimension(json!({"dimension": 5}), &[DIMENSIONS])]
#[case::data_type(json!({"data_type": "byte"}), &[BYTES])]
#[case::bytes(json!({"training_field": "b", "data_type": "byte"}), &[])]
#[case::packed_bytes(
    json!({"training_field": "b", "data_type": "byte", "method": {"name": "ivf", "parameters": {"encoder": {"name": "sq"}}}}),
    &[
        "parameter validation failed for MethodComponentContext parameter [encoder].",
        "encoder is not supported for vector data type [byte]",
    ]
)]
#[case::method_first(
    json!({"dimension": 5, "method": {"name": "hnsw"}}),
    &["Method does not require training.", DIMENSIONS]
)]
fn the_field_has_such_vectors(#[case] more: Value, #[case] wrong: &[&str]) {
    let mappings = json!({"settings": {"index.knn": true}, "mappings": {"properties": {
        "v": {"type": "knn_vector", "dimension": 4},
        "b": {"type": "knn_vector", "dimension": 4, "data_type": "byte"},
        "m": {"type": "knn_vector", "model_id": "none"},
        "t": {"type": "text"},
    }}});
    let mappings = CreateBody::parse(mappings.to_string().as_bytes()).unwrap();
    let training = read(&more);
    let field = fields::lookup(&mappings.mappings, &training.field);
    assert_eq!(training.wrong(None, true, field), wrong);
}

#[test]
fn everything_else_wrong_is_told_too() {
    let training = read(&json!({"description": "x".repeat(1001)}));
    let expected = [
        "Preferred node \"n\" does not exist",
        "Description exceeds limit of 1000 characters",
        "Index \"train\" does not exist.",
    ];
    assert_eq!(training.wrong(Some("n"), false, None), expected);
    let training = read(&json!({"description": "x".repeat(1000)}));
    assert_eq!(
        training.wrong(None, false, None),
        ["Index \"train\" does not exist."]
    );
}

#[test]
fn there_are_enough_vectors_or_not() {
    let codes = json!({"method": {"name": "ivf", "parameters": {
        "nlist": 20, "encoder": {"name": "pq", "parameters": {"m": 2, "code_size": 4}},
    }}});
    let training = read(&codes);
    assert_eq!(
        training.check_count(15).unwrap_err().reason,
        "Validation Failed: 1: Number of training points should be greater than 16;"
    );
    assert!(training.check_count(16).is_ok());
    let why = "Failed to execute training. Number of training points (19) should be at least as large as number of clusters (20)";
    assert_eq!(training.failure(19).as_deref(), Some(why));
    assert_eq!(training.failure(20), None);

    let mut few = codes;
    few["max_training_vector_count"] = json!(15);
    let few = read(&few);
    assert!(few.check_count(100).is_err());
    let why = "Failed to execute training. Number of training points (15) should be at least as large as number of clusters (20)";
    assert_eq!(few.failure(100).as_deref(), Some(why));
}
