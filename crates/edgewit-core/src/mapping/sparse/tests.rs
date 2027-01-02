//! What OpenSearch 3.10.1 says of the methods of a `sparse_vector` field.

use rstest::rstest;
use serde_json::{Value, json};

use crate::mapping::{MappingUpdate, Mappings};

fn mapping(method: &Value) -> Value {
    json!({"properties": {"v": {"type": "sparse_vector", "method": method}}})
}

fn refused(field: &Value) -> String {
    let body = json!({"properties": {"v": field}});
    Mappings::parse(&body).unwrap_err().reason
}

fn parameters(given: &Value) -> Value {
    json!({"name": "seismic", "parameters": given})
}

#[rstest]
#[case::name(json!({"name": "seismic"}), json!({"name": "seismic", "parameters": {}}))]
#[case::usual_engine(json!({"name": "seismic", "engine": "LUCENE"}), json!({"name": "seismic", "parameters": {}}))]
#[case::null(parameters(&json!(null)), parameters(&json!(null)))]
#[case::at_the_ends(
    parameters(&json!({"summary_prune_ratio": 1, "n_postings": 1, "cluster_ratio": 0.99, "approximate_threshold": 0})),
    parameters(&json!({"summary_prune_ratio": 1, "n_postings": 1, "cluster_ratio": 0.99, "approximate_threshold": 0}))
)]
#[case::text(
    parameters(&json!({"quantization_ceiling_ingest": "2.5", "forward_index": "shared", "clustering_batch_size": "1"})),
    parameters(&json!({"quantization_ceiling_ingest": "2.5", "forward_index": "shared", "clustering_batch_size": "1"}))
)]
fn a_method_is_kept(#[case] method: Value, #[case] shown: Value) {
    let mappings = Mappings::parse(&mapping(&method)).unwrap();
    assert_eq!(
        mappings.render()["properties"],
        mapping(&shown)["properties"]
    );
}

#[rstest]
#[case::nothing(json!({"type": "sparse_vector"}), "[sparse_vector] requires [method] parameter")]
#[case::null(json!({"type": "sparse_vector", "method": null}), "[method] on mapper [v] of type [sparse_vector] must not have a [null] value")]
#[case::impact(json!({"type": "sparse_vector", "method": {"name": "seismic"}, "positive_score_impact": true}), "unknown parameter [positive_score_impact] on mapper [v] of type [sparse_vector]")]
fn a_field_needs_a_method(#[case] field: Value, #[case] why: &str) {
    assert_eq!(refused(&field), why);
}

#[rstest]
#[case::text(json!("seismic"), "Unable to parse mapping into SparseMethodContext. Object not of type \"Map\"")]
#[case::empty(json!({}), "name needs to be set")]
#[case::null(json!({"name": null}), "Cannot invoke \"String.isEmpty()\" because \"name\" is null")]
#[case::number(json!({"name": 1}), "class java.lang.Integer cannot be cast to class java.lang.String (java.lang.Integer and java.lang.String are in module java.base of loader 'bootstrap')")]
#[case::other(json!({"name": "hnsw"}), "[method.name]: hnsw is not supported")]
#[case::more(json!({"name": "seismic", "x": 1}), "Invalid parameter: x")]
#[case::engine(json!({"name": "seismic", "engine": "faiss"}), "engine needs to be valid engine")]
#[case::native(json!({"name": "seismic", "engine": "Native"}), "[engine]: the native sparse engine is disabled: both [plugins.neural_search.sparse.native_engine_feature_enabled] and [plugins.neural_search.sparse.native_engine_enabled] must be enabled")]
#[case::list(parameters(&json!([1])), "Unable to parse parameters for main method component")]
#[case::object(parameters(&json!({"n_postings": {"a": 1}})), "Value should not be map")]
#[case::text_for_a_whole_number(parameters(&json!({"n_postings": "10"})), "class java.lang.String cannot be cast to class java.lang.Integer (java.lang.String and java.lang.Integer are in module java.base of loader 'bootstrap')")]
#[case::text_of_base_16(parameters(&json!({"n_postings": "0x10"})), "class java.lang.String cannot be cast to class java.lang.Integer (java.lang.String and java.lang.Integer are in module java.base of loader 'bootstrap')")]
#[case::forward_index(parameters(&json!({"forward_index": "per_block"})), "[forward_index]: per_block is only supported with the native engine")]
#[case::batch(parameters(&json!({"clustering_batch_size": 10_000})), "[clustering_batch_size]: 10000 is only supported with the native engine")]
fn another_method_is_refused(#[case] method: Value, #[case] why: &str) {
    assert_eq!(refused(&mapping(&method)["properties"]["v"]), why);
}

#[rstest]
#[case::low(
    json!({"n_postings": 0, "cluster_ratio": 0, "summary_prune_ratio": 0, "approximate_threshold": -1,
        "quantization_ceiling_ingest": 0, "quantization_ceiling_search": 0, "clustering_batch_size": 0, "forward_index": "x"}),
    "1: Parameter [summary_prune_ratio] must be in (0, 1];2: Parameter [n_postings] must be a positive integer;3: Parameter \
     [cluster_ratio] must be in (0, 1);4: Parameter [approximate_threshold] must be a non-negative integer;5: Parameter \
     [quantization_ceiling_ingest] must be a positive float number;6: Parameter [quantization_ceiling_search] must be a \
     positive float number;7: Parameter [forward_index] must be one of [shared, per_block];8: Parameter \
     [clustering_batch_size] must be in [1, 10000];"
)]
#[case::high(
    json!({"cluster_ratio": 1, "summary_prune_ratio": 1.1, "clustering_batch_size": 10_001}),
    "1: Parameter [summary_prune_ratio] must be in (0, 1];2: Parameter [cluster_ratio] must be in (0, 1);3: Parameter \
     [clustering_batch_size] must be in [1, 10000];"
)]
#[case::types(
    json!({"n_postings": 1.5, "cluster_ratio": true}),
    "1: Parameter [n_postings] must be of java.lang.Integer type;2: Parameter [cluster_ratio] must be of java.lang.Float type;"
)]
#[case::unknown(json!({"yy": 2, "zz": 1}), "1: Unknown parameter 'yy' found;2: Unknown parameter 'zz' found;")]
fn all_that_is_wrong_is_said(#[case] given: Value, #[case] why: &str) {
    let refused = refused(&mapping(&parameters(&given))["properties"]["v"]);
    assert_eq!(refused, format!("Validation Failed: {why}"));
}

#[rstest]
#[case::same(json!({"name": "seismic", "engine": "lucene"}), None)]
#[case::other_parameters(
    parameters(&json!({"n_postings": 5})),
    Some("Mapper for [v] conflicts with existing mapper:\n\tCannot update parameter [method] from [seismic] to [seismic]")
)]
fn the_method_stays(#[case] method: Value, #[case] why: Option<&str>) {
    let mut mappings = Mappings::parse(&mapping(&json!({"name": "seismic"}))).unwrap();
    let update = MappingUpdate::parse(&mapping(&method)).unwrap();
    let refused = mappings.merge(&update).err().map(|refused| refused.reason);
    assert_eq!(refused.as_deref(), why);
}
