//! Tools that find documents by what they mean. The model server embeds a text as its length, so the nearest text is the
//! one that is as long.

use rstest::rstest;
use serde_json::{Value, json};

use crate::setup::{App, app};

#[rstest]
#[case::by_vectors(json!({"type": "VectorDBTool"}), json!("four"))]
#[case::for_a_model(
    json!({"type": "RAGTool", "parameters": {"query_type": "neural", "enable_content_generation": "false"}}),
    json!("four")
)]
#[tokio::test]
async fn a_tool_finds_by_meaning(
    #[future(awt)] app: App,
    #[case] mut tool: Value,
    #[case] expected: Value,
) {
    app.model().await;
    let vector = json!({"type": "knn_vector", "dimension": 3, "space_type": "l2"});
    let index = json!({"settings": {"index.knn": true}, "mappings": {"properties": {"v": vector}}});
    app.done("PUT /texts", index).await;
    for text in ["x", "four", "eight888"] {
        let document = json!({"t": text, "v": [text.len(), 0.5, -1.25]});
        let request = format!("PUT /texts/_doc/{text}?refresh=true");
        let (status, answer) = app.call(&request, Some(document)).await;
        assert_eq!(status, 201, "{answer}");
    }
    for (name, value) in [
        ("index", "texts"),
        ("embedding_field", "v"),
        ("embedding_model_id", "m"),
        ("model_id", "m"),
        ("source_field", "[\"t\"]"),
        ("input", "${parameters.question}"),
        ("k", "1"),
    ] {
        tool["parameters"][name] = json!(value);
    }
    let agent = json!({"name": "a", "agent_id": "a", "type": "flow", "tools": [tool]});
    app.done("POST /_plugins/_ml/agents/_register", agent).await;
    let question = json!({"parameters": {"question": "fiver"}});
    let answer = app
        .done("POST /_plugins/_ml/agents/a/_execute", question)
        .await;
    let said = answer["inference_results"][0]["output"][0]["result"].as_str();
    let hits: Vec<Value> = said
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("a document"))
        .collect();
    assert_eq!(hits.len(), 1, "{answer}");
    assert_eq!(hits[0]["_source"]["t"], expected);
}
