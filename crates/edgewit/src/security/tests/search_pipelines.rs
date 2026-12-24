//! Search pipelines (ADR 0228): a processor sees what the caller may see, of the request as of the answer.

use serde_json::{Value, json};

use super::restricted::{admin, people};

#[tokio::test]
async fn a_pipeline_reads_only_own_documents_without_hidden_fields() {
    let (fixture, (name, value)) = people().await;
    let stored = json!({
        "request_processors": [{"filter_query": {"query": {"prefix": {"ssn": "111"}}}}],
    });
    let index = json!({"index.search.default_pipeline": "by_ssn"});
    admin(&fixture.server, "PUT", "/_search/pipeline/by_ssn", &stored).await;
    let search = async |body: Value| -> Value {
        let request = fixture.server.post("/people/_search");
        let request = request.add_header(name.clone(), value.clone());
        request.json(&body).await.json()
    };
    let renamed = json!([{"rename_field": {"field": "ssn", "target_field": "shown", "ignore_missing": true}}]);

    let everyone = search(json!({"search_pipeline": {"response_processors": renamed}})).await;
    let found = search(json!({"search_pipeline": "by_ssn"})).await;
    admin(&fixture.server, "PUT", "/people/_settings", &index).await;
    let by_default = search(json!({})).await;

    assert_eq!(everyone["hits"]["total"]["value"], 2, "{everyone}");
    assert!(!everyone.to_string().contains("111"), "{everyone}");
    assert_eq!(found["hits"]["total"]["value"], 0, "{found}");
    assert_eq!(by_default["hits"]["total"]["value"], 0, "{by_default}");
}
