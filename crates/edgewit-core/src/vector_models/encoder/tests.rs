//! The answers are those of OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::{Value, json};

use super::Encoder;
use crate::{
    vector::{DataType, Space},
    vector_models::method::Vectors,
};

fn vectors(dimension: usize, data_type: DataType) -> Vectors {
    Vectors {
        dimension,
        data_type,
        space: Space::L2,
    }
}

fn encoder(name: &str, parameters: &Value) -> Encoder {
    Encoder::parse(&json!({"name": name, "parameters": parameters})).unwrap()
}

#[rstest]
#[case::nothing(json!(null), "Unable to parse MethodComponent")]
#[case::number(json!({"name": 5}), "Component name should be a string")]
#[case::no_name(json!({"parameters": null}), "name needs to be set")]
#[case::list(json!({"name": "pq", "parameters": []}), "Unable to parse parameters for  method component")]
#[case::more(json!({"name": "pq", "x": 1}), "Invalid parameter for MethodComponentContext: x")]
fn what_is_no_encoder_is_refused(#[case] given: Value, #[case] why: &str) {
    assert_eq!(Encoder::parse(&given).unwrap_err().reason, why);
}

#[rstest]
#[case::flat("flat", json!({}), Some("1x"))]
#[case::sq("sq", json!({}), Some("2x"))]
#[case::sq_16("sq", json!({"bits": 16}), Some("2x"))]
#[case::sq_4("sq", json!({"bits": 4}), Some("8x"))]
#[case::sq_2("sq", json!({"bits": 2}), Some("16x"))]
#[case::sq_1("sq", json!({"bits": 1}), Some("32x"))]
#[case::binary("binary", json!({"bits": 2}), Some("16x"))]
#[case::binary_without_bits("binary", json!({}), None)]
#[case::pq_without_size("pq", json!({"m": 3}), None)]
#[case::pq_without_parts("pq", json!({"code_size": 0}), None)]
#[case::none("pq", json!({"m": 4, "code_size": 100}), Some("1x"))]
#[case::by_2("pq", json!({"m": 8, "code_size": 16}), Some("2x"))]
#[case::by_4("pq", json!({"m": 8, "code_size": 8}), Some("4x"))]
#[case::by_8("pq", json!({"m": 4, "code_size": 8}), Some("8x"))]
#[case::by_16("pq", json!({"m": 2, "code_size": 8}), Some("16x"))]
#[case::by_32("pq", json!({"m": 1, "code_size": 8}), Some("32x"))]
#[case::by_64("pq", json!({"m": 1, "code_size": 4}), Some("64x"))]
#[case::unknown("nope", json!({}), None)]
fn an_encoder_has_a_level(
    #[case] name: &str,
    #[case] parameters: Value,
    #[case] level: Option<&str>,
) {
    let level_of = encoder(name, &parameters).level(vectors(8, DataType::Float), "ivf");
    assert_eq!(level_of.unwrap(), level);
}

const M: &str = "parameter validation failed for Integer parameter [m].";
const SIZE: &str = "parameter validation failed for Integer parameter [code_size].";

#[rstest]
#[case::no_part("pq", json!({"m": 3, "code_size": 8}), "ivf", M)]
#[case::no_parts("pq", json!({"m": 0, "code_size": 8}), "ivf", M)]
#[case::text(
    "pq", json!({"m": "a", "code_size": 8}), "ivf",
    "value is not an instance of Integer for Integer parameter [m]."
)]
#[case::no_size("pq", json!({"m": 2, "code_size": 0}), "ivf", SIZE)]
#[case::large_size("pq", json!({"m": 2, "code_size": 128}), "ivf", SIZE)]
#[case::size_of_hnsw("pq", json!({"m": 2, "code_size": 4}), "hnsw", SIZE)]
#[case::bits("binary", json!({"bits": 3}), "ivf", "parameter validation failed for Integer parameter [bits].")]
fn a_level_needs_right_parameters(
    #[case] name: &str,
    #[case] parameters: Value,
    #[case] method: &str,
    #[case] why: &str,
) {
    let level = encoder(name, &parameters).level(vectors(4, DataType::Float), method);
    let expected = format!("Validation Failed: 1: {why};");
    assert_eq!(level.unwrap_err().reason, expected);
}

#[rstest]
#[case::flat("flat", json!({}), 0)]
#[case::sq("sq", json!({"bits": 4}), 0)]
#[case::pq("pq", json!({}), 1000)]
#[case::code_size("pq", json!({"code_size": 8}), 256)]
#[case::large("pq", json!({"code_size": 100}), u64::MAX)]
#[case::negative("pq", json!({"code_size": -1}), u64::MAX)]
fn codes_are_learned_from_enough_vectors(
    #[case] name: &str,
    #[case] parameters: Value,
    #[case] least: u64,
) {
    let encoder = encoder(name, &parameters);
    assert_eq!(encoder.least(), least);
    assert_eq!(encoder.learns(), name == "pq");
    assert_eq!(encoder.packs(), name != "flat");
}

#[rstest]
#[case::none(json!({}), DataType::Byte, None)]
#[case::other_type(json!({"bits": "x"}), DataType::Float, None)]
#[case::fp16(json!({"bits": 16, "type": "fp16", "clip": true}), DataType::Float, None)]
#[case::needed(
    json!({"type": "fp16"}), DataType::Float,
    Some("Parameter [bits] is required for encoder [sq] on indices created with version 3.6.0 or later. Supported values: [16, 1, 2, 4]")
)]
#[case::unknown(json!({"bits": 3}), DataType::Float, Some("Unsupported bits value: 3. Supported values: [16, 1, 2, 4]"))]
#[case::clip(
    json!({"bits": 4, "clip": true}), DataType::Float,
    Some("Parameter [clip] is not supported when [bits=4] for encoder [sq]. Clipping is only applicable for fp16 quantization (bits=16).")
)]
#[case::kind(
    json!({"bits": 1, "type": "fp16"}), DataType::Float,
    Some("Parameter [type] is not supported when [bits=1] for encoder [sq]. The type parameter is only applicable for fp16 quantization (bits=16).")
)]
fn the_parameters_of_sq_go_together(
    #[case] parameters: Value,
    #[case] data_type: DataType,
    #[case] why: Option<&str>,
) {
    let refused = encoder("sq", &parameters).check(data_type).err();
    let expected = why.map(|why| format!("Validation Failed: 1: {why};"));
    assert_eq!(refused.map(|err| err.reason), expected);
    // Nothing else has such rules.
    assert!(encoder("pq", &parameters).check(data_type).is_ok());
}

#[rstest]
#[case::flat("flat", json!({}), true)]
#[case::flat_with_more("flat", json!({"x": 1}), false)]
#[case::sq("sq", json!({"bits": 16, "type": "bf16", "clip": false}), true)]
#[case::sq_bits("sq", json!({"bits": 3}), false)]
#[case::sq_type("sq", json!({"type": "x"}), false)]
#[case::sq_clip("sq", json!({"clip": "x"}), false)]
#[case::binary("binary", json!({"bits": 1, "random_rotation": true, "enable_adc": false}), true)]
#[case::binary_flag("binary", json!({"enable_adc": 1}), false)]
#[case::binary_bits("binary", json!({"bits": 16}), false)]
#[case::pq("pq", json!({"m": 4, "code_size": 127}), true)]
#[case::pq_parts("pq", json!({"m": 3}), false)]
#[case::pq_more("pq", json!({"bits": 1}), false)]
#[case::unknown("nope", json!({}), false)]
fn the_parameters_fit_or_not(#[case] name: &str, #[case] parameters: Value, #[case] fits: bool) {
    let encoder = encoder(name, &parameters);
    assert_eq!(encoder.fits(vectors(4, DataType::Float), "ivf"), fits);
}

#[rstest]
#[case::flat("flat", [true, true, true])]
#[case::sq("sq", [true, true, false])]
#[case::pq("pq", [true, false, false])]
#[case::binary("binary", [true, false, false])]
fn an_encoder_packs_some_types(#[case] name: &str, #[case] expected: [bool; 3]) {
    let types = [DataType::Float, DataType::HalfFloat, DataType::Byte];
    let encoder = encoder(name, &json!({}));
    assert_eq!(
        types.map(|data_type| encoder.fits(vectors(4, data_type), "ivf")),
        expected
    );
}

#[rstest]
#[case::most_parts(1023, true)]
#[case::too_many_parts(1024, false)]
fn vectors_have_so_many_parts(#[case] parts: usize, #[case] fits: bool) {
    let encoder = encoder("pq", &json!({"m": parts, "code_size": 8}));
    assert_eq!(encoder.fits(vectors(parts, DataType::Float), "hnsw"), fits);
}

#[test]
fn a_level_chooses_an_encoder() {
    let shown = |level| Encoder::of(level).shown();
    let sq = |parameters: Value| json!({"name": "sq", "parameters": parameters});
    assert_eq!(shown("1x"), json!({"name": "flat", "parameters": {}}));
    assert_eq!(
        shown("2x"),
        sq(json!({"bits": 16, "type": "fp16", "clip": false}))
    );
    assert_eq!(shown("8x"), sq(json!({"bits": 4})));
    assert_eq!(shown("16x"), sq(json!({"bits": 2})));
    assert_eq!(shown("32x"), sq(json!({"bits": 1})));
}
