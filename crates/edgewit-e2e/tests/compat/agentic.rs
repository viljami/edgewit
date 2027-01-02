//! Questions in place of queries (ADR 0506), as OpenSearch 3.10.1 refuses them before a model is asked. What an agent makes of
//! one is in Edgewit's own tests.
//! <https://docs.opensearch.org/3.10/vector-search/ai-search/agentic-search/index/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, unique_name},
    stored_scripts::answers,
};

/// `PUT` of a pipeline that has only the processor `step` in its list `list`.
fn stored(list: &str, step: &Value) -> (&'static str, &'static str, Option<Value>) {
    let mut pipeline = json!({});
    pipeline[list] = json!([step]);
    ("PUT", "/_search/pipeline/P-a", Some(pipeline))
}

#[tokio::test]
async fn processors_are_checked_when_they_are_stored() {
    let prefix = unique_name("agentic-put");
    let translator = |options: Value| {
        stored(
            "request_processors",
            &json!({"agentic_query_translator": options}),
        )
    };
    let context =
        |options: Value| stored("response_processors", &json!({"agentic_context": options}));
    let requests = [
        translator(json!({})),
        translator(json!({"agent_id": ""})),
        translator(json!({"agent_id": 1})),
        translator(json!({"agent_id": "a b"})),
        translator(json!({"agent_id": "a".repeat(101)})),
        translator(json!({"agent_id": "a", "embedding_model_id": " "})),
        translator(json!({"agent_id": "a", "embedding_model_id": "a/b"})),
        translator(json!({"agent_id": "a", "x": 1})),
        translator(
            json!({"agent_id": "a", "embedding_model_id": "m", "tag": "t", "ignore_failure": true}),
        ),
        context(json!({"dsl_query": "x"})),
        context(json!({"agent_steps_summary": 1})),
        context(json!({"x": true})),
        context(json!({"dsl_query": true, "agent_steps_summary": false})),
        ("GET", "/_search/pipeline/P-a", None),
        ("DELETE", "/_search/pipeline/P-a", None),
    ];
    assert_json_snapshot!(
        "agentic_processors_stored",
        answers(&prefix, &requests).await
    );
}

/// Causes with the address of a node or the id of an index in them are left out.
#[tokio::test]
async fn questions_are_refused() {
    let prefix = unique_name("agentic");
    ok("PUT", &format!("/{prefix}-a"), None).await;
    let ask = |query: Value| ("POST", "/P-a/_search", Some(json!({"query": query})));
    let agentic = |options: Value| ask(json!({"agentic": options}));
    let requests = [
        agentic(json!({})),
        agentic(json!({"query_text": " "})),
        agentic(json!({"query_text": "a", "x": 1})),
        agentic(json!({"query_text": {"a": 1}})),
        agentic(json!({"query_text": ["a"]})),
        agentic(json!({"query_text": "a".repeat(1001)})),
        agentic(json!({"query_text": "a", "query_fields": vec!["f"; 26]})),
        (
            "POST",
            "/P-a/_validate/query",
            Some(json!({"query": {"agentic": {"query_text": "a"}}})),
        ),
        (
            "POST",
            "/P-a/_validate/query",
            Some(json!({"query": {"bool": {"must": [{"agentic": {"x": 1}}]}}})),
        ),
    ];
    assert_json_snapshot!(
        "agentic_questions_refused",
        answers(&prefix, &requests).await
    );

    for query in [
        json!({"agentic": {"query_text": "a", "query_fields": vec!["f"; 25], "memory_id": "m"}}),
        json!({"bool": {"must": [{"agentic": {"query_text": "a".repeat(1000)}}]}}),
    ] {
        let (status, answer) = crate::call::call(
            "POST",
            &format!("/{prefix}-a/_search"),
            Some(&json!({"query": query}).to_string()),
        )
        .await;
        assert_eq!(status.as_u16(), 400, "{answer}");
        let cause = &answer["error"]["root_cause"][0];
        assert_eq!(cause["type"], "query_shard_exception");
        let why = "failed to create query: Agentic search query must be used as top-level query, not nested inside other queries. Should be used with agentic_query_translator search processor";
        assert_eq!(cause["reason"], why);
    }
    delete_index_quietly(&format!("{prefix}-a")).await;
}
