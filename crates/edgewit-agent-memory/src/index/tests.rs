use rstest::rstest;
use serde_json::{Value, json};

use super::{body, check_shared, containers, pipeline};
use crate::{config::Config, kind::Kind};

fn config(value: &Value) -> Config {
    Config::read(Some(value), &|| "0a1b2c3d".to_owned()).expect("a configuration")
}

fn dense() -> Config {
    config(&json!({
        "index_prefix": "mem", "use_system_index": false, "llm_id": "l",
        "embedding_model_type": "TEXT_EMBEDDING", "embedding_model_id": "m", "embedding_dimension": 3,
        "strategies": [{"type": "SEMANTIC", "namespace": ["user"]}],
        "index_settings": {"working_memory_index": {"number_of_shards": 2}},
    }))
}

fn sparse() -> Config {
    config(&json!({
        "index_prefix": "mem", "llm_id": "l", "embedding_model_type": "SPARSE_ENCODING",
        "embedding_model_id": "s", "strategies": [{"type": "SEMANTIC", "namespace": ["user"]}],
    }))
}

/// Without the owner, as each index has it.
fn fields(config: &Config, kind: Kind) -> Vec<String> {
    let body = body(config, kind, 1);
    let fields = body["mappings"]["properties"].as_object().expect("fields");
    fields.keys().cloned().collect()
}

#[rstest]
#[case::sessions(Kind::Sessions, &[
    "additional_info", "agents", "created_time", "last_updated_time", "memory_container_id", "metadata",
    "namespace", "namespace_size", "owner", "owner_id", "pinned", "summary", "tenant_id",
])]
#[case::working(Kind::Working, &[
    "binary_data", "checkpoint_id", "created_time", "infer", "last_updated_time", "memory_container_id",
    "message_id", "messages", "metadata", "namespace", "namespace_size", "owner", "owner_id",
    "parameters", "payload_type", "session_id", "structured_data", "structured_data_blob", "tags",
    "tenant_id",
])]
#[case::long_term(Kind::LongTerm, &[
    "created_time", "last_updated_time", "memory", "memory_container_id", "memory_embedding",
    "namespace", "namespace_size", "owner_id", "pinned", "strategy_id", "strategy_type", "tags",
])]
#[case::history(Kind::History, &[
    "action", "after", "before", "created_time", "error", "memory_container_id", "memory_id",
    "namespace", "namespace_size", "owner_id", "pinned", "tags", "tenant_id",
])]
fn an_index_has_the_fields_of_opensearch(#[case] kind: Kind, #[case] expected: &[&str]) {
    assert_eq!(fields(&dense(), kind), expected);
}

#[test]
fn a_field_is_of_the_type_that_searches_need() {
    let body = body(&dense(), Kind::Sessions, 1);
    let fields = &body["mappings"]["properties"];
    assert_eq!(fields["summary"], json!({"type": "text"}));
    assert_eq!(fields["namespace"], json!({"type": "flat_object"}));
    let time = json!({"type": "date", "format": "strict_date_time||epoch_millis"});
    assert_eq!(fields["created_time"], time);
}

#[rstest]
#[case::ours(dense(), Kind::Sessions, json!({"number_of_shards": 1, "number_of_replicas": 1}))]
#[case::as_the_container_says(dense(), Kind::Working, json!({"number_of_shards": 2}))]
#[case::with_vectors(dense(), Kind::LongTerm, json!({
    "number_of_shards": 1, "number_of_replicas": 1, "index.knn": true,
    "index.default_pipeline": "mem-memory-long-term-embedding",
}))]
#[case::with_words(sparse(), Kind::LongTerm, json!({
    "number_of_shards": 1, "number_of_replicas": 1, "index.hidden": true,
    "index.default_pipeline": ".plugins-ml-am-mem-memory-long-term-embedding",
}))]
fn an_index_has_settings(#[case] config: Config, #[case] kind: Kind, #[case] expected: Value) {
    assert_eq!(body(&config, kind, 1)["settings"], expected);
}

#[test]
fn a_model_makes_what_a_fact_means() {
    let embedding = |config: &Config| {
        body(config, Kind::LongTerm, 0)["mappings"]["properties"]["memory_embedding"].clone()
    };
    let expected = json!({
        "type": "knn_vector", "dimension": 3,
        "method": {
            "name": "hnsw", "engine": "lucene", "space_type": "cosinesimil",
            "parameters": {"ef_construction": 100, "m": 16},
        },
    });
    assert_eq!(embedding(&dense()), expected);
    assert_eq!(embedding(&sparse()), json!({"type": "rank_features"}));
    let made = |config: &Config| pipeline(config).expect("a pipeline")["processors"].clone();
    let options =
        |model: &str| json!({"model_id": model, "field_map": {"memory": "memory_embedding"}});
    assert_eq!(made(&dense()), json!([{"text_embedding": options("m")}]));
    assert_eq!(made(&sparse()), json!([{"sparse_encoding": options("s")}]));
    assert_eq!(pipeline(&config(&json!({}))), None);
}

#[test]
fn containers_are_found_by_who_may_use_them() {
    let fields = &containers()["properties"];
    assert_eq!(fields["owner"]["type"], "nested");
    assert_eq!(
        fields["backend_roles"]["fields"]["keyword"]["type"],
        "keyword"
    );
}

fn vectors(dimension: i64) -> Value {
    json!({"memory_embedding": {"type": "knn_vector", "dimension": dimension}})
}

fn of_model(name: &str) -> Value {
    json!({"processors": [{"text_embedding": {"model_id": name}}]})
}

#[test]
fn containers_with_the_same_model_share_an_index() {
    let shared = check_shared(&dense(), "i", &vectors(3), Some(&of_model("m")));
    assert_eq!(shared, Ok(()));
}

#[rstest]
#[case::no_embedding(
    json!({}), Some(of_model("m")),
    "Index 'i' already exists but the mapping is malformed or missing embedding configuration."
)]
#[case::no_pipeline(
    vectors(3),
    None,
    "Index 'i' exists but the required ingest pipeline 'i-embedding' is missing."
)]
#[case::no_model(
    vectors(3), Some(json!({"processors": [{"set": {}}]})),
    "Ingest pipeline 'i-embedding' exists but is not configured correctly (missing model_id in processor)."
)]
#[case::another_dimension(
    vectors(4),
    Some(of_model("m")),
    "with different settings:\n  • dimension: existing=4, requested=3\n\nThis"
)]
#[case::another_model(
    vectors(3),
    Some(of_model("x")),
    "with different settings:\n  • embedding_model_id: existing='x', requested='m'\n\nThis"
)]
#[case::another_kind(
    json!({"memory_embedding": {"type": "rank_features"}}),
    Some(json!({"processors": [{"sparse_encoding": {"model_id": "m"}}]})),
    "with different settings:\n  • embedding_model_type: existing='SPARSE_ENCODING', requested='TEXT_EMBEDDING'\n  • dimension: existing=null, requested=3\n\nThis shared index was configured with:\n  embedding_model_id: \"m\"\n  embedding_model_type: \"SPARSE_ENCODING\"\n\nTo"
)]
#[case::what_is_there(
    vectors(4),
    Some(of_model("m")),
    "configured with:\n  embedding_model_id: \"m\"\n  embedding_model_type: \"TEXT_EMBEDDING\"\n  dimension: 4\n\nTo"
)]
fn an_index_for_something_else_is_not_shared(
    #[case] fields: Value,
    #[case] pipeline: Option<Value>,
    #[case] reason: &str,
) {
    let refused = check_shared(&dense(), "i", &fields, pipeline.as_ref()).expect_err("refused");
    assert!(refused.reason.contains(reason), "{}", refused.reason);
}

#[test]
fn words_have_no_dimension_to_differ_in() {
    let pipeline = json!({"processors": [{"sparse_encoding": {"model_id": "s"}}]});
    let refused = check_shared(&sparse(), "i", &vectors(3), Some(&pipeline)).expect_err("refused");
    assert!(
        !refused.reason.contains("dimension: existing"),
        "{}",
        refused.reason
    );
}
