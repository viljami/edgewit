//! The answers are those of OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Definition, Tuning, Vectors, level};
use crate::{
    mapping::Method,
    vector::{DataType, Space},
};

const VECTORS: Vectors = Vectors {
    dimension: 4,
    data_type: DataType::Float,
    space: Space::L2,
};

fn method(name: &str, parameters: &Value) -> Method {
    Method::parse(&json!({"name": name, "engine": "faiss", "parameters": parameters})).unwrap()
}

fn completed(given: Option<&Method>, tuned: Tuning) -> Result<Definition, String> {
    Definition::complete(given, VECTORS, tuned).map_err(|err| err.reason)
}

#[test]
fn what_a_request_leaves_out_is_opensearchs() {
    let shown = |name: &str, parameters: Value| {
        let made = completed(Some(&method(name, &parameters)), Tuning::default()).unwrap();
        let mut shown = made.shown();
        assert_eq!(shown["name"], name);
        (shown["parameters"].take(), made.level, made.is_sketched())
    };
    let flat = json!({"name": "flat", "parameters": {}});
    let expected = json!({"nlist": 4, "nprobes": 1, "encoder": flat});
    assert_eq!(shown("ivf", json!({})), (expected, Some("1x"), false));

    let pq = json!({"name": "pq", "parameters": {"m": 2, "code_size": 8}});
    let expected = json!({"m": 16, "ef_construction": 256, "ef_search": 5, "encoder": pq});
    let given = json!({"encoder": pq, "ef_search": 5});
    assert_eq!(shown("hnsw", given), (expected, Some("8x"), true));

    let pq = json!({"name": "pq", "parameters": {"m": 4, "code_size": 8}});
    let expected = json!({"m": 16, "ef_construction": 100, "ef_search": 100, "encoder": pq});
    let given = json!({"encoder": pq});
    assert_eq!(shown("hnsw", given), (expected, Some("4x"), false));
}

#[rstest]
#[case::nothing(None, false, "flat", "1x")]
#[case::on_disk(None, true, "sq", "32x")]
#[case::level(Some("16x"), false, "sq", "16x")]
#[case::both(Some("8x"), true, "sq", "8x")]
#[case::none_on_disk(Some("1x"), true, "flat", "1x")]
fn tuning_chooses_the_encoder(
    #[case] level: Option<&str>,
    #[case] on_disk: bool,
    #[case] encoder: &str,
    #[case] expected: &str,
) {
    let made = completed(None, Tuning { level, on_disk }).unwrap();
    assert_eq!(made.level, Some(expected));
    let shown = made.shown();
    assert_eq!(shown["name"], "ivf");
    assert_eq!(shown["parameters"]["encoder"]["name"], encoder);
    assert_eq!(made.packs(), encoder != "flat");
}

#[rstest]
#[case::lucene("4x", "Lucene is the only engine that supports 4x compression")]
#[case::unsupported(
    "64x",
    "Validation Failed: 1: \"faiss\" with \"float\" data type does not support \"64x\" compression;"
)]
#[case::conflict(
    "2x",
    "Validation Failed: 1: Cannot specify an encoder that conflicts with the provided compression level;"
)]
fn a_level_that_cannot_be_is_refused(#[case] level: &str, #[case] why: &str) {
    let given = method(
        "ivf",
        &json!({"encoder": {"name": "sq", "parameters": {"bits": 1}}}),
    );
    let tuned = |level| Tuning {
        level: Some(level),
        on_disk: false,
    };
    assert_eq!(completed(Some(&given), tuned(level)).unwrap_err(), why);
    assert!(completed(Some(&given), tuned("32x")).is_ok());
}

const NLIST: &str = "parameter validation failed for Integer parameter [nlist].";

#[rstest]
#[case::right("ivf", json!({"nlist": 19_999, "nprobes": 1}), &[])]
#[case::no_clusters("ivf", json!({"nlist": 0, "x": 1}), &["Unknown parameter 'x' found", NLIST])]
#[case::too_many_clusters("ivf", json!({"nlist": 20_000}), &[NLIST])]
#[case::text(
    "ivf", json!({"nprobes": "x"}),
    &["value is not an instance of Integer for Integer parameter [nprobes]."]
)]
#[case::large(
    "ivf", json!({"nprobes": 1_i64 << 40}),
    &["value is not an instance of Integer for Integer parameter [nprobes]."]
)]
#[case::encoder(
    "ivf", json!({"encoder": {"name": "nope"}}),
    &["parameter validation failed for MethodComponentContext parameter [encoder]."]
)]
#[case::nothing_to_learn("hnsw", json!({}), &["Method does not require training."])]
#[case::codes("hnsw", json!({"m": 30_000, "encoder": {"name": "pq"}}), &[])]
#[case::hnsw(
    "hnsw", json!({"ef_search": 0, "encoder": {"name": "pq"}}),
    &["parameter validation failed for Integer parameter [ef_search]."]
)]
#[case::flat("flat", json!({"encoder": {"name": "pq"}}), &["Method does not require training."])]
fn everything_wrong_is_told(#[case] name: &str, #[case] parameters: Value, #[case] wrong: &[&str]) {
    let made = completed(Some(&method(name, &parameters)), Tuning::default()).unwrap();
    assert_eq!(made.wrong(VECTORS), wrong);
}

#[rstest]
#[case::l1(DataType::Float, Space::L1, &["\"ivf\" with \"faiss\" configuration does not support space type: \"l1\"."])]
#[case::linf(DataType::Float, Space::Linf, &["\"ivf\" with \"faiss\" configuration does not support space type: \"linf\"."])]
#[case::hamming(DataType::Float, Space::Hamming, &["\"ivf\" with \"faiss\" configuration does not support space type: \"hamming\"."])]
#[case::cosine(DataType::Float, Space::Cosine, &[])]
#[case::half_float(DataType::HalfFloat, Space::L2, &["Method \"ivf\" is not supported for vector data type \"HALF_FLOAT\"."])]
fn some_vectors_have_no_models(
    #[case] data_type: DataType,
    #[case] space: Space,
    #[case] wrong: &[&str],
) {
    let vectors = Vectors {
        data_type,
        space,
        ..VECTORS
    };
    let made = Definition::complete(None, vectors, Tuning::default()).unwrap();
    assert_eq!(made.wrong(vectors), wrong);
}

#[test]
fn it_needs_a_vector_for_each_cluster() {
    let clusters = |name: &str, parameters: Value| {
        let made = completed(Some(&method(name, &parameters)), Tuning::default()).unwrap();
        (made.clusters(), made.least())
    };
    assert_eq!(clusters("ivf", json!({"nlist": 7})), (7, 0));
    let codes = json!({"encoder": {"name": "pq", "parameters": {"code_size": 3}}});
    assert_eq!(clusters("hnsw", codes), (0, 8));
}

#[test]
fn a_level_has_a_known_name() {
    assert_eq!(level("").unwrap(), None);
    assert_eq!(level("64x").unwrap(), Some("64x"));
    let refused = level("3x").unwrap_err();
    assert_eq!(refused.reason, "Invalid compression level: \"[3x]\"");
}
