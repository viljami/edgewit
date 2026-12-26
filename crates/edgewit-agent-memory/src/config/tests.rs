use edgewit_ml::Refusal;
use rstest::rstest;
use serde_json::{Value, json};

use super::Config;
use crate::kind::Kind;

fn random() -> String {
    "0a1b2c3d".to_owned()
}

fn read(value: &Value) -> Result<Config, Refusal> {
    let config = Config::read(Some(value), &random)?;
    config.check().map(|()| config)
}

/// One that learns facts.
fn full() -> Value {
    json!({
        "index_prefix": "mem", "llm_id": "llm", "embedding_model_type": "text_embedding",
        "embedding_model_id": "emb", "embedding_dimension": 3,
        "strategies": [{"id": "sem", "type": "semantic", "namespace": ["user"]}],
    })
}

fn full_with(name: &str, value: Value) -> Config {
    let mut full = full();
    full[name] = value;
    read(&full).expect("a configuration")
}

#[test]
fn nothing_said_is_the_defaults() {
    let config = Config::read(None, &random).expect("a configuration");
    let expected = json!({
        "index_prefix": "default", "disable_history": false, "disable_session": false,
        "use_system_index": true,
    });
    assert_eq!(config.show(), expected);
}

#[test]
fn a_configuration_is_kept_as_it_is_shown() {
    let mut wanted = full();
    wanted["max_infer_size"] = json!("3");
    wanted["parameters"] = json!({"llm_result_path": "$.a"});
    wanted["index_settings"] = json!({"session_index": {"index": {"number_of_shards": "2"}}});
    wanted["disable_history"] = json!(true);
    let config = read(&wanted).expect("a configuration");
    let shown = config.show();
    let expected = json!({
        "index_prefix": "mem", "llm_id": "llm", "embedding_model_type": "TEXT_EMBEDDING",
        "embedding_model_id": "emb", "embedding_dimension": 3, "max_infer_size": 3,
        "strategies": [{"id": "sem", "enabled": null, "type": "SEMANTIC", "namespace": ["user"]}],
        "index_settings": {"session_index": {"index": {"number_of_shards": "2"}}},
        "parameters": {"llm_result_path": "$.a"},
        "disable_history": true, "disable_session": false, "use_system_index": true,
    });
    assert_eq!(shown, expected);
    assert_eq!(read(&shown), Ok(config));
}

#[test]
fn a_sparse_model_has_no_dimension() {
    let config =
        read(&json!({"embedding_model_type": "SPARSE_ENCODING", "embedding_model_id": "s"}));
    let shown = config.expect("a configuration").show();
    assert_eq!(shown.get("embedding_dimension"), Some(&Value::Null));
}

#[rstest]
#[case::no_kind_of_model(
    json!({"embedding_model_id": "x"}),
    "Embedding model type is required when embedding model ID is provided"
)]
#[case::no_model(
    json!({"embedding_model_type": "TEXT_EMBEDDING"}),
    "Embedding model ID is required when embedding model type is provided"
)]
#[case::no_dimension(
    json!({"embedding_model_type": "TEXT_EMBEDDING", "embedding_model_id": "x"}),
    "Dimension is required for TEXT_EMBEDDING"
)]
#[case::a_dimension_for_words(
    json!({"embedding_model_type": "SPARSE_ENCODING", "embedding_model_id": "x", "embedding_dimension": 3}),
    "Dimension is not allowed for SPARSE_ENCODING"
)]
#[case::another_model(
    json!({"embedding_model_type": "REMOTE", "embedding_model_id": "x"}),
    "Embedding model type must be either TEXT_EMBEDDING or SPARSE_ENCODING"
)]
#[case::a_model_that_there_is_not(
    json!({"embedding_model_type": "ZZ", "embedding_model_id": "x"}), "Wrong function name"
)]
#[case::too_many_facts(json!({"max_infer_size": 11}), "Maximum infer size cannot exceed 10")]
#[case::a_word_for_a_number(json!({"max_infer_size": "x"}), "For input string: \"x\"")]
#[case::strategies_without_models(
    json!({"strategies": [{"type": "SEMANTIC", "namespace": ["u"]}]}),
    "Strategies require both an LLM model and embedding model to be configured. Missing: LLM model and embedding model. Strategies use LLM for fact extraction and embedding model for semantic search."
)]
#[case::strategies_without_an_embedding_model(
    json!({"llm_id": "x", "strategies": [{"type": "SEMANTIC", "namespace": ["u"]}]}),
    "Strategies require both an LLM model and embedding model to be configured. Missing: embedding model (embedding_model_id, embedding_model_type, dimension). Strategies use LLM for fact extraction and embedding model for semantic search."
)]
#[case::strategies_without_a_language_model(
    json!({
        "embedding_model_type": "SPARSE_ENCODING", "embedding_model_id": "x",
        "strategies": [{"type": "SEMANTIC", "namespace": ["u"]}],
    }),
    "Strategies require both an LLM model and embedding model to be configured. Missing: LLM model (llm_id). Strategies use LLM for fact extraction and embedding model for semantic search."
)]
#[case::working_memory_for_days(
    json!({"retention_policy": {"working": {"retention_days": 3}}}),
    "Working memory retention cannot be configured directly. Working memory is deleted when its parent session expires. To control message lifetime, configure retention on \"sessions\" instead."
)]
#[case::history_for_days(
    json!({"retention_policy": {"history": {"retention_days": 3}}}),
    "retention_days is not supported for history memory type"
)]
#[case::another_memory(
    json!({"retention_policy": {"zz": {}}}), "unknown memory type: zz"
)]
#[case::none_kept(
    json!({"retention_policy": {"sessions": {"max_count": 0}}}),
    "max_count must be a positive integer or null"
)]
fn a_configuration_that_cannot_be(#[case] value: Value, #[case] reason: &str) {
    let refused = read(&value).expect_err("no configuration");
    assert_eq!((refused.status, refused.reason.as_str()), (400, reason));
}

#[test]
fn as_many_facts_as_can_be_compared() {
    assert_eq!(full_with("max_infer_size", json!(10)).facts(), 10);
}

#[test]
fn memories_cannot_run_out_yet() {
    let value = json!({"retention_policy": {"sessions": {"retention_days": 1, "max_count": 1}}});
    let refused = read(&value).expect_err("no configuration");
    assert_eq!(refused.status, 403);
    assert!(
        refused.reason.starts_with("Cannot set retention_policy:"),
        "{}",
        refused.reason
    );
    assert!(read(&json!({"retention_policy": null})).is_ok());
}

#[rstest]
#[case::of_the_node(
    json!(true), json!(null),
    [
        ".plugins-ml-am-mem-memory-sessions", ".plugins-ml-am-mem-memory-working",
        ".plugins-ml-am-mem-memory-long-term", ".plugins-ml-am-mem-memory-history",
    ]
)]
#[case::of_the_user(
    json!(false), json!(null),
    ["mem-memory-sessions", "mem-memory-working", "mem-memory-long-term", "mem-memory-history"]
)]
#[case::without_sessions(
    json!(false), json!("disable_session"),
    ["", "mem-memory-working", "mem-memory-long-term", "mem-memory-history"]
)]
#[case::without_history(
    json!(false), json!("disable_history"),
    ["mem-memory-sessions", "mem-memory-working", "mem-memory-long-term", ""]
)]
fn the_indices(#[case] system: Value, #[case] off: Value, #[case] expected: [&str; 4]) {
    let mut value = full();
    value["use_system_index"] = system;
    if let Some(off) = off.as_str() {
        value[off] = json!(true);
    }
    let config = read(&value).expect("a configuration");
    let names = Kind::ALL.map(|kind| config.index(kind).unwrap_or_default());
    assert_eq!(names, expected);
}

#[test]
fn a_container_that_learns_nothing_has_no_facts() {
    let config = full_with("strategies", json!([]));
    assert_eq!(config.index(Kind::LongTerm), None);
    assert_eq!(config.index(Kind::History), None);
}

#[test]
fn indices_of_a_user_have_a_name_that_nobody_else_has() {
    let config = read(&json!({"use_system_index": false, "index_prefix": " "}));
    assert_eq!(config.expect("a configuration").prefix, "0a1b2c3d");
}

#[rstest]
#[case::nothing(json!({}), json!({}))]
#[case::another_language_model(json!({"llm_id": "new"}), json!({"llm_id": "new"}))]
#[case::more_facts(json!({"max_infer_size": 7}), json!({"max_infer_size": 7}))]
#[case::what_stays(json!({"index_prefix": "x", "disable_history": true, "parameters": {"a": 1}}), json!({}))]
#[case::the_same_model(json!({"embedding_dimension": 3}), json!({}))]
fn a_change(#[case] change: Value, #[case] expected: Value) {
    let mut config = full_with("max_infer_size", json!(4));
    let mut shown = config.show();
    config.update(&change, &random).expect("a change");
    for (name, value) in expected.as_object().expect("fields") {
        shown[name] = value.clone();
    }
    assert_eq!(config.show(), shown);
}

#[test]
fn a_container_can_begin_to_learn() {
    let mut config = Config::read(None, &random).expect("a configuration");
    let mut change = full();
    change["strategies"][0]["id"] = json!(null);
    config.update(&change, &random).expect("a change");
    let shown = config.show();
    assert_eq!(shown["strategies"][0]["id"], "semantic_0a1b2c3d");
    assert_eq!(shown["max_infer_size"], 5);
    assert_eq!(shown["index_prefix"], "default");
}

#[rstest]
#[case::another_model(json!({
    "embedding_model_type": "TEXT_EMBEDDING", "embedding_model_id": "other", "embedding_dimension": 3,
}))]
#[case::another_kind(json!({"embedding_model_type": "SPARSE_ENCODING", "embedding_model_id": "emb"}))]
#[case::another_dimension(json!({"embedding_dimension": 4}))]
fn what_facts_mean_is_settled_with_the_first_strategy(#[case] change: Value) {
    let mut config = full_with("max_infer_size", json!(4));
    let refused = config.update(&change, &random).expect_err("no change");
    let expected = "Cannot change embedding configuration once strategies are configured. The long-term memory index already exists with specific embedding mappings. Current: {embedding_model_id=emb, embedding_model_type=TEXT_EMBEDDING, dimension=3}. Create a new memory container if you need different embedding configuration.";
    assert_eq!(refused.reason, expected);
    let mut config = full_with("strategies", json!([]));
    config.update(&change, &random).expect("a change");
}

#[test]
fn the_number_of_facts_that_are_compared() {
    assert_eq!(full_with("max_infer_size", json!(2)).facts(), 2);
    assert_eq!(full_with("max_infer_size", json!(null)).facts(), 5);
}
