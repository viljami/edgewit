//! Models (ADR 0341): only who may call one may have it called, for a search or for a document.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

mod agentic;
mod semantic;
mod trained;

use super::{as_user, fixture, indices};

const FORBIDDEN: &str =
    "no permissions for [cluster:admin/opensearch/ml/predict] and User [name=writer";
const MISSING: &str = "Failed to find model with the provided model id: m";

#[rstest]
#[case::allowed("admin", 404, MISSING)]
#[case::not_allowed("writer", 403, FORBIDDEN)]
#[tokio::test]
async fn a_model_is_called_only_for_who_may_call_it(
    #[case] user: &str,
    #[case] status: u16,
    #[case] expected: &str,
) {
    let fixture = fixture();
    let server = &fixture.server;
    indices(server).await;
    let embed = json!({"text_embedding": {"model_id": "m", "field_map": {"msg": "v"}}});
    let (name, value) = as_user("admin");
    let pipeline = server
        .put("/_ingest/pipeline/embed")
        .add_header(name, value);
    let pipeline = pipeline.json(&json!({"processors": [embed]}));
    pipeline.await.assert_status_ok();

    let (name, value) = as_user(user);
    let search = json!({"query": {"neural": {"v": {"query_text": "x", "model_id": "m"}}}});
    let search = server.post("/logs-a/_search").json(&search);
    let write = server
        .put("/logs-a/_doc/1?pipeline=embed")
        .json(&json!({"msg": "x"}));
    for request in [search, write] {
        let answer = request.add_header(name.clone(), value.clone()).await;
        assert_eq!(answer.status_code().as_u16(), status);
        let answer: Value = answer.json();
        let reason = answer["error"]["reason"].as_str().unwrap();
        assert!(reason.starts_with(expected), "{answer}");
    }
    let body = "{\"index\":{\"_index\":\"logs-a\",\"pipeline\":\"embed\"}}\n{\"msg\":\"x\"}\n{\"index\":{\"_index\":\"logs-a\"}}\n{\"msg\":\"x\"}\n";
    let bulk = server.post("/_bulk").content_type("application/x-ndjson");
    let answer: Value = bulk.text(body).add_header(name, value).await.json();
    let items = &answer["items"];
    assert_eq!(items[0]["index"]["status"], status, "{answer}");
    assert_eq!(items[1]["index"]["status"], 201, "{answer}");
}

/// The model that ranks the hits of a search is called after it, for its caller.
#[rstest]
#[case::allowed("admin", 404, MISSING)]
#[case::not_allowed("writer", 403, FORBIDDEN)]
#[tokio::test]
async fn hits_are_ranked_only_for_who_may_call_the_model(
    #[case] user: &str,
    #[case] status: u16,
    #[case] expected: &str,
) {
    let fixture = fixture();
    let server = &fixture.server;
    indices(server).await;
    let (name, value) = as_user(user);
    let write = server.put("/logs-a/_doc/1?refresh=true");
    let write = write.json(&json!({"msg": "x"}));
    let written = write.add_header(name.clone(), value.clone()).await;
    written.assert_status(StatusCode::CREATED);
    let rerank =
        json!({"ml_opensearch": {"model_id": "m"}, "context": {"document_fields": ["msg"]}});
    let search = json!({
        "search_pipeline": {"response_processors": [{"rerank": rerank}]},
        "ext": {"rerank": {"query_context": {"query_text": "x"}}},
    });
    let refused = |answer: &Value| {
        let reason = answer["error"]["reason"].as_str().unwrap();
        assert!(reason.starts_with(expected), "{answer}");
    };
    let one = server.post("/logs-a/_search").json(&search);
    let one = one.add_header(name.clone(), value.clone()).await;
    assert_eq!(one.status_code().as_u16(), status);
    refused(&one.json());
    let several = server
        .post("/_msearch")
        .content_type("application/x-ndjson");
    let several = several.text(format!("{{\"index\": \"logs-a\"}}\n{search}\n"));
    let several: Value = several.add_header(name, value).await.json();
    refused(&several["responses"][0]);
}

#[tokio::test]
async fn who_is_not_known_has_no_model_called() {
    let fixture = fixture();
    let search = json!({"query": {"neural": {"v": {"query_text": "x", "model_id": "m"}}}});
    let answer = fixture.server.post("/_search").json(&search).await;
    answer.assert_status(StatusCode::UNAUTHORIZED);
}
