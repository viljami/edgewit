//! What a `knn_vector` field may be made of. The answers are those of OpenSearch 3.10.1.

use std::fmt::Write as _;

use insta::assert_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{create_body::CreateBody, mapping::MappingUpdate};

/// The mapping of a field `v` as an index with `index.knn: knn` shows it, or why it is refused.
fn mapped(field: &Value, knn: bool) -> Result<Value, String> {
    let body = json!({"settings": {"index.knn": knn}, "mappings": {"properties": {"v": field}}});
    let parsed = CreateBody::parse(body.to_string().as_bytes()).map_err(|err| err.reason)?;
    Ok(parsed.mappings.render()["properties"]["v"].take())
}

/// What becomes of a field of 8 dimensions with each of `params`.
fn each(params: &[Value], knn: bool) -> String {
    let mut out = String::new();
    for params in params {
        let mut field = json!({"type": "knn_vector", "dimension": 8});
        for (name, value) in params.as_object().unwrap() {
            field[name] = value.clone();
        }
        let shown = match mapped(&field, knn) {
            Ok(mut shown) => {
                let shown = shown.as_object_mut().unwrap();
                shown.remove("type");
                Value::Object(shown.clone()).to_string()
            }
            Err(why) => why.replace("Failed to parse mapping [_doc]: ", "refused: "),
        };
        writeln!(out, "{params}\n  {shown}").unwrap();
    }
    out
}

#[test]
fn parameters_are_checked_and_shown() {
    let params = [
        json!({}),
        json!({"dimension": "4"}),
        json!({"dimension": 4.7}),
        json!({"dimension": 0}),
        json!({"dimension": null}),
        json!({"dimension": 16000}),
        json!({"dimension": 16001}),
        json!({"data_type": "FLOAT"}),
        json!({"data_type": "half_float"}),
        json!({"data_type": "byte", "mode": "on_disk"}),
        json!({"data_type": "byte", "compression_level": "4x"}),
        json!({"data_type": "binary"}),
        json!({"data_type": "binary", "dimension": 12}),
        json!({"data_type": "binary", "space_type": "l2"}),
        json!({"data_type": "int"}),
        json!({"space_type": "L2"}),
        json!({"space_type": "undefined"}),
        json!({"space_type": "l1"}),
        json!({"space_type": "linf", "method": {"name": "flat"}}),
        json!({"space_type": "hamming"}),
        json!({"space_type": "x"}),
        json!({"mode": "in_memory", "compression_level": "1x"}),
        json!({"mode": null, "compression_level": ""}),
        json!({"mode": "x"}),
        json!({"compression_level": "3x"}),
        json!({"engine": "lucene", "compression_level": "4x"}),
        json!({"engine": "faiss", "compression_level": "4x"}),
        json!({"engine": "x"}),
        json!({"doc_values": false, "store": false, "index": true}),
        json!({"doc_values": true, "store": true}),
        json!({"doc_values": "x"}),
        json!({"ignore_above": 3}),
    ];

    assert_snapshot!(each(&params, true), @r#"
    {}
      {"dimension":8}
    {"dimension":"4"}
      {"dimension":4}
    {"dimension":4.7}
      refused: Unable to parse [dimension] from provided value [4.7] for vector [v]
    {"dimension":0}
      refused: Dimension value must be greater than 0 for vector: v
    {"dimension":null}
      refused: [dimension] on mapper [v] of type [knn_vector] must not have a [null] value
    {"dimension":16000}
      {"dimension":16000}
    {"dimension":16001}
      refused: Validation Failed: 1: Dimension value cannot be greater than 16000 for vector with engine: faiss;
    {"data_type":"FLOAT"}
      {"dimension":8}
    {"data_type":"half_float"}
      {"data_type":"HALF_FLOAT","dimension":8}
    {"data_type":"byte","mode":"on_disk"}
      refused: Mode cannot be used for non-float data type for field v
    {"compression_level":"4x","data_type":"byte"}
      refused: Compression cannot be used for non-float data type for field v
    {"data_type":"binary"}
      {"data_type":"BINARY","dimension":8}
    {"data_type":"binary","dimension":12}
      refused: Validation Failed: 1: Dimension should be multiply of 8 for binary vector data type;
    {"data_type":"binary","space_type":"l2"}
      refused: Space type [l2] is not supported with [binary] data type
    {"data_type":"int"}
      refused: Invalid value provided for [data_type] field. Supported values are [binary,byte,float,half_float]
    {"space_type":"L2"}
      {"dimension":8,"space_type":"L2"}
    {"space_type":"undefined"}
      {"dimension":8}
    {"space_type":"l1"}
      refused: Validation Failed: 1: "hnsw" with "faiss" configuration does not support space type: "l1".;
    {"method":{"name":"flat"},"space_type":"linf"}
      {"dimension":8,"method":{"name":"flat","parameters":{},"space_type":"linf"},"space_type":"linf"}
    {"space_type":"hamming"}
      refused: Space type [hamming] is not supported with [float] data type
    {"space_type":"x"}
      refused: Unable to find space: x . Valid values are: [l2, cosinesimil, l1, linf, innerproduct, hamming]
    {"compression_level":"1x","mode":"in_memory"}
      {"compression_level":"1x","dimension":8,"mode":"in_memory"}
    {"compression_level":"","mode":null}
      {"dimension":8}
    {"mode":"x"}
      refused: Unknown value [x] for field [mode] - accepted values are [null, in_memory, on_disk]
    {"compression_level":"3x"}
      refused: Unknown value [3x] for field [compression_level] - accepted values are [, 1x, 2x, 4x, 8x, 16x, 32x]
    {"compression_level":"4x","engine":"lucene"}
      {"compression_level":"4x","dimension":8,"engine":"lucene"}
    {"compression_level":"4x","engine":"faiss"}
      refused: Lucene is the only engine that supports 4x compression
    {"engine":"x"}
      refused: Invalid engine type: x. If an engine definition for this name exists, it may have failed to load; check startup warnings.
    {"doc_values":false,"index":true,"store":false}
      {"dimension":8}
    {"doc_values":true,"store":true}
      {"dimension":8,"doc_values":true,"store":true}
    {"doc_values":"x"}
      refused: Failed to parse value [x] as only [true] or [false] are allowed.
    {"ignore_above":3}
      refused: unknown parameter [ignore_above] on mapper [v] of type [knn_vector]
    "#);
}

#[test]
fn a_method_is_checked_and_shown() {
    let params = [
        json!({"name": "hnsw"}),
        json!({"name": "hnsw", "engine": "lucene", "space_type": "innerproduct", "parameters": {"m": 8}}),
        json!({"name": "hnsw", "parameters": {"ef_construction": 1, "ef_search": 1, "encoder": {"name": "flat"}}}),
        json!({"name": "hnsw", "parameters": null}),
        json!({"name": "hnsw", "parameters": 5}),
        json!({"name": "hnsw", "parameters": {"x": 1}}),
        json!({"name": "hnsw", "parameters": {"m": "x"}}),
        json!({"name": "hnsw", "parameters": {"m": 0}}),
        json!({"name": "hnsw", "engine": "x"}),
        json!({"name": "hnsw", "engine": "nmslib"}),
        json!({"name": "hnsw", "space_type": "x"}),
        json!({"name": "hnsw", "x": 1}),
        json!({"name": "ivf"}),
        json!({"name": "flat"}),
        json!({"name": "x"}),
        json!({}),
        json!("x"),
        json!(null),
    ];
    let mut params: Vec<Value> = params.map(|method| json!({"method": method})).to_vec();
    params.extend([
        json!({"method": {"name": "hnsw", "space_type": "l2"}, "space_type": "innerproduct"}),
        json!({"method": {"name": "hnsw", "space_type": "l2"}, "space_type": "l2"}),
        json!({"method": {"name": "flat"}, "mode": "on_disk"}),
        json!({"method": {"name": "hnsw"}, "mode": "on_disk"}),
    ]);

    assert_snapshot!(each(&params, true), @r#"
    {"method":{"name":"hnsw"}}
      {"dimension":8,"method":{"engine":"faiss","name":"hnsw","parameters":{},"space_type":"l2"}}
    {"method":{"engine":"lucene","name":"hnsw","parameters":{"m":8},"space_type":"innerproduct"}}
      {"dimension":8,"method":{"engine":"lucene","name":"hnsw","parameters":{"m":8},"space_type":"innerproduct"}}
    {"method":{"name":"hnsw","parameters":{"ef_construction":1,"ef_search":1,"encoder":{"name":"flat"}}}}
      {"dimension":8,"method":{"engine":"faiss","name":"hnsw","parameters":{"ef_construction":1,"ef_search":1,"encoder":{"name":"flat"}},"space_type":"l2"}}
    {"method":{"name":"hnsw","parameters":null}}
      {"dimension":8,"method":{"engine":"faiss","name":"hnsw","parameters":{},"space_type":"l2"}}
    {"method":{"name":"hnsw","parameters":5}}
      refused: Unable to parse parameters for main method component
    {"method":{"name":"hnsw","parameters":{"x":1}}}
      refused: Validation Failed: 1: Unknown parameter 'x' found;
    {"method":{"name":"hnsw","parameters":{"m":"x"}}}
      refused: Validation Failed: 1: value is not an instance of Integer for Integer parameter [m].;
    {"method":{"name":"hnsw","parameters":{"m":0}}}
      refused: Validation Failed: 1: parameter validation failed for Integer parameter [m].;
    {"method":{"engine":"x","name":"hnsw"}}
      refused: Invalid engine: x
    {"method":{"engine":"nmslib","name":"hnsw"}}
      refused: nmslib engine is deprecated in OpenSearch  and cannot be used for new index creation in OpenSearch from  3.0.0.
    {"method":{"name":"hnsw","space_type":"x"}}
      refused: Unable to find space: x . Valid values are: [l2, cosinesimil, l1, linf, innerproduct, hamming]
    {"method":{"name":"hnsw","x":1}}
      refused: Invalid parameter: x
    {"method":{"name":"ivf"}}
      refused: Validation Failed: 1: "method" requires training.;
    {"method":{"name":"flat"}}
      {"dimension":8,"method":{"name":"flat","parameters":{},"space_type":"l2"}}
    {"method":{"name":"x"}}
      refused: Invalid method name: x
    {"method":{}}
      refused: name needs to be set
    {"method":"x"}
      refused: Unable to parse mapping into KNNMethodContext. Object not of type "Map"
    {"method":null}
      refused: [method] on mapper [v] of type [knn_vector] must not have a [null] value
    {"method":{"name":"hnsw","space_type":"l2"},"space_type":"innerproduct"}
      refused: Cannot specify conflicting space types: "[l2]" "[innerproduct]"
    {"method":{"name":"hnsw","space_type":"l2"},"space_type":"l2"}
      {"dimension":8,"method":{"engine":"faiss","name":"hnsw","parameters":{},"space_type":"l2"},"space_type":"l2"}
    {"method":{"name":"flat"},"mode":"on_disk"}
      refused: Validation Failed: 1: "mode" is not supported for the "flat" method;
    {"method":{"name":"hnsw"},"mode":"on_disk"}
      {"dimension":8,"method":{"engine":"faiss","name":"hnsw","parameters":{},"space_type":"l2"},"mode":"on_disk"}
    "#);
}

#[test]
fn without_index_knn_only_scripts_search_it() {
    let params = [
        json!({}),
        json!({"space_type": "l1"}),
        json!({"dimension": 17000}),
        json!({"engine": "faiss"}),
        json!({"method": {"name": "hnsw"}}),
        json!({"mode": "on_disk"}),
        json!({"compression_level": "4x"}),
        json!({"model_id": "m"}),
    ];

    assert_snapshot!(each(&params, false), @r#"
    {}
      {"dimension":8,"doc_values":true}
    {"space_type":"l1"}
      {"dimension":8,"doc_values":true,"space_type":"l1"}
    {"dimension":17000}
      {"dimension":17000,"doc_values":true}
    {"engine":"faiss"}
      {"dimension":8,"doc_values":true,"engine":"faiss"}
    {"method":{"name":"hnsw"}}
      refused: Cannot set modelId or method parameters when index.knn setting is false
    {"mode":"on_disk"}
      refused: Compression and mode can not be specified in a flat mapping configuration for field: v
    {"compression_level":"4x"}
      refused: Compression and mode can not be specified in a flat mapping configuration for field: v
    {"model_id":"m"}
      refused: Cannot specify both a modelId and dimension in the mapping: v
    "#);
}

#[test]
fn a_dimension_is_needed() {
    assert_eq!(
        mapped(&json!({"type": "knn_vector"}), true).unwrap_err(),
        "Failed to parse mapping [_doc]: Dimension value missing for vector: v"
    );
}

/// What becomes of a field that names a model.
#[rstest]
#[case::alone(json!({"model_id": "m"}), Ok(json!({"model_id": "m"})))]
#[case::a_number(json!({"model_id": 3}), Ok(json!({"model_id": "3"})))]
#[case::empty(json!({"model_id": ""}), Ok(json!({"model_id": ""})))]
#[case::data_type(json!({"model_id": "m", "data_type": "byte"}), Ok(json!({"model_id": "m", "data_type": "BYTE"})))]
#[case::nothing(
    json!({"model_id": null, "dimension": 4}),
    Err("[model_id] on mapper [v] of type [knn_vector] must not have a [null] value")
)]
#[case::method(
    json!({"model_id": "m", "method": {"name": "hnsw"}}),
    Err("Method and model can not be both specified in the mapping: v")
)]
#[case::space(
    json!({"model_id": "m", "space_type": "l2"}),
    Err("TopLevel Space type and model can not be both specified in the mapping")
)]
#[case::mode(
    json!({"model_id": "m", "mode": "on_disk"}),
    Err("Compression and mode can not be specified in a model mapping configuration for field: v")
)]
#[case::level(
    json!({"model_id": "m", "compression_level": "2x"}),
    Err("Compression and mode can not be specified in a model mapping configuration for field: v")
)]
fn a_model_says_what_vectors_are(#[case] mut field: Value, #[case] expected: Result<Value, &str>) {
    field["type"] = "knn_vector".into();
    let expected = expected.map(|mut shown| {
        shown["type"] = "knn_vector".into();
        shown
    });
    let expected = expected.map_err(|why| format!("Failed to parse mapping [_doc]: {why}"));
    assert_eq!(mapped(&field, true), expected);
}

#[test]
fn some_names_are_not_for_vectors() {
    let named = |name: &str| {
        let body =
            json!({"mappings": {"properties": {name: {"type": "knn_vector", "dimension": 1}}}});
        CreateBody::parse(body.to_string().as_bytes())
            .map(drop)
            .map_err(|err| err.reason)
    };

    assert_eq!(named("a-b_c"), Ok(()));
    assert_eq!(
        named("a b").unwrap_err(),
        "Failed to parse mapping [_doc]: Vector field name must not include invalid characters of [' ', '\"', '*', '\\', \
         '<', '|', ',', '>', '/', '?']. Provided field name=[a b] had a disallowed character [ ]"
    );
}

#[test]
fn what_a_field_is_does_not_change() {
    let own = json!({
        "type": "knn_vector", "dimension": 2, "space_type": "l2", "method": {"name": "hnsw"}, "mode": "in_memory",
        "compression_level": "1x", "engine": "faiss",
    });
    let changes = [
        json!({}),
        json!({"dimension": 3}),
        json!({"data_type": "half_float"}),
        json!({"space_type": "innerproduct"}),
        json!({"method": {"name": "flat"}}),
        json!({"mode": "on_disk"}),
        json!({"compression_level": "2x"}),
        json!({"engine": "lucene"}),
    ];
    let mut out = String::new();
    for change in changes {
        let body = json!({"settings": {"index.knn": true}, "mappings": {"properties": {"v": own}}});
        let mut mappings = CreateBody::parse(body.to_string().as_bytes())
            .unwrap()
            .mappings;
        let mut field = own.clone();
        for (name, value) in change.as_object().unwrap() {
            field[name] = value.clone();
        }
        let update = MappingUpdate::parse(&json!({"properties": {"v": field}})).unwrap();
        let answer = mappings.merge(&update).map_err(|err| err.reason);
        writeln!(out, "{change}\n  {answer:?}").unwrap();
    }

    assert_snapshot!(out, @r#"
    {}
      Ok(())
    {"dimension":3}
      Err("Mapper for [v] conflicts with existing mapper:\n\tCannot update parameter [dimension] from [2] to [3]")
    {"data_type":"half_float"}
      Err("Mapper for [v] conflicts with existing mapper:\n\tCannot update parameter [data_type] from [FLOAT] to [HALF_FLOAT]")
    {"space_type":"innerproduct"}
      Err("Mapper for [v] conflicts with existing mapper:\n\tCannot update parameter [space_type] from [l2] to [innerproduct]")
    {"method":{"name":"flat"}}
      Err("Mapper for [v] conflicts with existing mapper:\n\tCannot update parameter [method] from [hnsw] to [flat]")
    {"mode":"on_disk"}
      Err("Mapper for [v] conflicts with existing mapper:\n\tCannot update parameter [mode] from [in_memory] to [on_disk]")
    {"compression_level":"2x"}
      Err("Mapper for [v] conflicts with existing mapper:\n\tCannot update parameter [compression_level] from [1x] to [2x]")
    {"engine":"lucene"}
      Err("Mapper for [v] conflicts with existing mapper:\n\tCannot update parameter [engine] from [faiss] to [lucene]")
    "#);
}

/// A vector of zeros has no direction to compare; for scripts it is kept.
#[test]
fn a_direction_is_needed_to_compare_directions() {
    let read = |knn: bool, value: Value| {
        let field = json!({"type": "knn_vector", "dimension": 2, "space_type": "cosinesimil"});
        let body =
            json!({"settings": {"index.knn": knn}, "mappings": {"properties": {"v": field}}});
        let mappings = CreateBody::parse(body.to_string().as_bytes())
            .unwrap()
            .mappings;
        let crate::mapping::FieldType::Knn(field) = &mappings.properties["v"] else {
            panic!("a field of vectors");
        };
        field
            .read("v", &value)
            .map_err(|refusal| (refusal.cause.reason, refusal.shown))
    };
    let zero = "zero vector is not supported when space type is [cosinesimil]".to_owned();

    assert_eq!(read(true, json!([0, 1])), Ok(vec![0.0, 1.0]));
    assert_eq!(read(true, json!([0, 0])), Err((zero.clone(), None)));
    let encoded = "AAAAAAAAAAA=";
    assert_eq!(
        read(true, json!(encoded)),
        Err((zero, Some(encoded.to_owned())))
    );
    assert_eq!(
        read(true, json!([1e-30, 0])),
        Err(("Cannot normalize a zero-length vector".to_owned(), None))
    );
    assert_eq!(read(false, json!([0, 0])), Ok(vec![0.0, 0.0]));
}

#[test]
fn parameters_of_every_field_are_those_of_a_vector_too() {
    let params = [
        json!({"doc_values": null}),
        json!({"store": null}),
        json!({"index": null}),
        json!({"meta": {"unit": "words"}, "copy_to": "w"}),
        json!({"fields": {"raw": {"type": "knn_vector", "dimension": 8}}}),
        json!({"coerce": true}),
        json!({"null_value": [1]}),
    ];

    assert_snapshot!(each(&params, true), @r#"
    {"doc_values":null}
      refused: [doc_values] on mapper [v] of type [knn_vector] must not have a [null] value
    {"store":null}
      refused: [store] on mapper [v] of type [knn_vector] must not have a [null] value
    {"index":null}
      {"dimension":8}
    {"copy_to":"w","meta":{"unit":"words"}}
      {"copy_to":["w"],"dimension":8,"meta":{"unit":"words"}}
    {"fields":{"raw":{"dimension":8,"type":"knn_vector"}}}
      {"dimension":8,"fields":{"raw":{"dimension":8,"type":"knn_vector"}}}
    {"coerce":true}
      refused: unknown parameter [coerce] on mapper [v] of type [knn_vector]
    {"null_value":[1]}
      refused: unknown parameter [null_value] on mapper [v] of type [knn_vector]
    "#);
}

/// A model stays with its field, and a field that has none gets none.
#[rstest]
#[case::the_same(json!({"model_id": "m"}), json!({"model_id": "m"}), Ok(()))]
#[case::another(
    json!({"model_id": "m"}),
    json!({"model_id": "o"}),
    Err("Mapper for [v] conflicts with existing mapper:\n\tCannot update parameter [model_id] from [m] to [o]")
)]
#[case::none(
    json!({"model_id": "m"}),
    json!({"dimension": 4}),
    Err("mapper [v] cannot be changed from type [knn_vector] to [knn_vector]")
)]
#[case::one(
    json!({"dimension": 4}),
    json!({"model_id": "m"}),
    Err("mapper [v] cannot be changed from type [knn_vector] to [knn_vector]")
)]
fn a_model_cannot_be_changed(
    #[case] before: Value,
    #[case] after: Value,
    #[case] expected: Result<(), &str>,
) {
    let mapping = |field: &Value| {
        let mut field = field.clone();
        field["type"] = "knn_vector".into();
        json!({"properties": {"v": field}})
    };
    let body = json!({"settings": {"index.knn": true}, "mappings": mapping(&before)});
    let mut mappings = CreateBody::parse(body.to_string().as_bytes())
        .unwrap()
        .mappings;
    let update = MappingUpdate::parse(&mapping(&after)).unwrap();
    let answer = mappings.merge(&update).map_err(|err| err.reason);
    assert_eq!(answer, expected.map_err(str::to_owned));
}
