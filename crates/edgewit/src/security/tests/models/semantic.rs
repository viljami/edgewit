//! Fields of the type `semantic` (ADR 0510): who makes one may read its model, and a search knows only the indices of its user.

use axum::{Json, Router, http::StatusCode, routing::post};
use serde_json::{Value, json};

use super::{
    super::{as_user, fixture, fixture::file, teams::Teams},
    indices,
};

/// Embeds each text as its length.
async fn embed(Json(asked): Json<Value>) -> Json<Value> {
    let texts = asked["input"].as_array().cloned().unwrap_or_default();
    let data = texts.iter().enumerate().map(|(index, text)| {
        let length = text.as_str().map_or(0, str::len);
        json!({"index": index, "embedding": [length, 1.0]})
    });
    Json(json!({"data": data.collect::<Vec<Value>>()}))
}

/// Registers a model that embeds, or that says it finds words; its id.
async fn model(teams: &Teams, url: &str, config: Value) -> Value {
    let connector = json!({
        "name": "c", "description": "d", "version": 1, "protocol": "http",
        "credential": {"key": "test-token"},
        "actions": [{
            "action_type": "predict", "method": "POST", "url": url,
            "request_body": "{\"input\": ${parameters.input}}",
            "pre_process_function": "connector.pre_process.openai.embedding",
            "post_process_function": "connector.post_process.openai.embedding",
        }],
    });
    let model = json!({
        "name": "m", "function_name": "remote", "description": "d", "connector": connector, "model_config": config,
    });
    let register = "POST /_plugins/_ml/models/_register?deploy=true";
    teams.ok("admin", register, Some(model)).await["model_id"].take()
}

/// Two indices whose fields do not go together are refused, with their names: only to who may search both.
#[tokio::test(flavor = "multi_thread")]
async fn indices_of_others_do_not_count() {
    let config = "config: {dynamic: {do_not_fail_on_forbidden: true, authc: {basic: {http_authenticator: {type: basic}, authentication_backend: {type: internal}}}}}";
    let teams = Teams::start_with(vec![("config.yml", file("config", config))]).await;
    teams
        .set(json!({
            "plugins.ml_commons.trusted_connector_endpoints_regex": ["http://127\\.0\\.0\\.1:.*"],
            "plugins.ml_commons.connector.private_ip_enabled": true,
        }))
        .await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.expect("a port");
    let url = format!("http://{}/", listener.local_addr().expect("an address"));
    let server = Router::new().route("/", post(embed));
    tokio::spawn(async move { axum::serve(listener, server).await });
    let dense = json!({
        "model_type": "TEXT_EMBEDDING", "embedding_dimension": 2, "framework_type": "SENTENCE_TRANSFORMERS",
        "additional_config": {"space_type": "l2"},
    });
    let sparse = json!({"model_type": "SPARSE_ENCODING"});
    for (index, config) in [("sums", dense), ("hidden", sparse)] {
        let id = model(&teams, &url, config).await;
        let field = json!({"type": "semantic", "model_id": id});
        let body =
            json!({"settings": {"index.knn": true}, "mappings": {"properties": {"f": field}}});
        teams
            .ok("admin", &format!("PUT /{index}"), Some(body))
            .await;
    }
    let document = Some(json!({"f": "text"}));
    teams
        .ok("ann", "PUT /sums/_doc/1?refresh=true", document)
        .await;
    let query = json!({"query": {"neural": {"f": {"query_text": "text"}}}});
    let request = "POST /sums,hidden/_search";
    let found = teams.ok("ann", request, Some(query.clone())).await;
    assert_eq!(found["hits"]["hits"][0]["_score"], 1.0, "{found}");
    let (status, refused) = teams.call("admin", request, Some(query)).await;
    assert_eq!(status, 400, "{refused}");
    let reason = refused["error"]["reason"].as_str().expect("a reason");
    assert!(
        reason.contains("a sparse model in the indices: [hidden/"),
        "{reason}"
    );
}

#[tokio::test]
async fn who_makes_a_field_may_read_its_model() {
    let fixture = fixture();
    let server = &fixture.server;
    indices(server).await;
    let body = json!({"properties": {"f": {"type": "semantic", "model_id": "m"}}});
    for (user, expected) in [
        (
            "admin",
            "Failed to fetch model [m]: Failed to find model with the provided model id: m",
        ),
        (
            "writer",
            "Failed to fetch model [m]: no permissions for [cluster:admin/opensearch/ml/models/get] and User [name=writer",
        ),
    ] {
        let (name, value) = as_user(user);
        let answer = server
            .put("/logs-a/_mapping")
            .add_header(name, value)
            .json(&body)
            .await;
        let status = answer.status_code();
        let answer: Value = answer.json();
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");
        let reason = answer["error"]["reason"].as_str().expect("a reason");
        assert!(reason.starts_with(expected), "{user}: {reason}");
    }
}
