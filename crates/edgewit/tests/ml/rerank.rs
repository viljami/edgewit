//! Hits in the order that a model gives them (ADR 0343). The model server scores a text by how long it is.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::{
    CONNECTORS, MODELS,
    setup::{App, app, reason},
};

fn rerank(model: &str) -> Value {
    json!({"rerank": {"ml_opensearch": {"model_id": model}, "context": {"document_fields": ["t"]}}})
}

/// A search that finds `long` last, unless a model changes that.
fn search(more: &Value) -> Value {
    let mut search = json!({
        "query": {"match": {"t": "cat"}},
        "ext": {"rerank": {"query_context": {"query_text_path": "query.match.t.query"}}},
    });
    let more = more.as_object().expect("more").clone();
    search.as_object_mut().expect("a search").extend(more);
    search
}

/// The index `texts` and the pipeline `best`, which asks the model `r`.
#[fixture]
async fn texts(#[future(awt)] app: App) -> App {
    let connector = json!({
        "connector_id": "r", "name": "ranker", "description": "Ranks", "version": 1, "protocol": "http",
        "credential": {"key": "test-token"},
        "actions": [{
            "action_type": "predict", "method": "POST", "url": app.url.replace("/embeddings", "/rerank"),
            "headers": {"Authorization": "Bearer ${credential.key}"},
            "request_body": "{\"query\": \"${parameters.query}\", \"documents\": ${parameters.documents}}",
            "pre_process_function": "connector.pre_process.cohere.rerank",
            "post_process_function": "connector.post_process.cohere.rerank",
        }],
    });
    app.done(&format!("POST {CONNECTORS}/_create"), connector)
        .await;
    let model =
        json!({"name": "r", "model_id": "r", "function_name": "remote", "connector_id": "r"});
    app.done(&format!("POST {MODELS}/_register"), model).await;
    let pipeline = json!({"response_processors": [rerank("r")]});
    app.done("PUT /_search/pipeline/best", pipeline).await;
    for (id, text) in [
        ("short", "cat"),
        ("middle", "cat, dog"),
        ("long", "cat, dog and mouse"),
    ] {
        let request = format!("PUT /texts/_doc/{id}?refresh=true");
        let (status, answer) = app.call(&request, Some(json!({"t": text}))).await;
        assert_eq!(status, 201, "{answer}");
    }
    app
}

/// The id and the score of each hit of `answer`.
fn order(answer: &Value) -> Value {
    let hits = answer["hits"]["hits"].as_array();
    let hits = hits.unwrap_or_else(|| panic!("{answer}")).iter();
    hits.map(|hit| json!([hit["_id"], hit["_score"]])).collect()
}

fn longest_first() -> Value {
    json!([["long", 18.0], ["middle", 8.0], ["short", 3.0]])
}

#[rstest]
#[tokio::test]
async fn a_model_ranks_what_a_search_found(#[future(awt)] texts: App) {
    let plain = texts.done("POST /texts/_search", search(&json!({}))).await;
    assert_eq!(plain["hits"]["hits"][0]["_id"], "short");
    let answer = texts
        .done(
            "POST /texts/_search?search_pipeline=best",
            search(&json!({})),
        )
        .await;
    assert_eq!(order(&answer), longest_first());
    assert_eq!(answer["hits"]["max_score"], 18.0);
    let heard = texts.heard.lock().expect("a lock").clone();
    let asked = json!({"query": "cat", "documents": ["cat", "cat, dog", "cat, dog and mouse"]});
    assert_eq!(heard.len(), 1, "one request for all hits");
    assert_eq!(
        (&heard[0].1, &heard[0].0["authorization"]),
        (&asked, &"Bearer test-token".parse().unwrap())
    );
}

#[rstest]
#[tokio::test]
async fn every_way_to_search_has_the_order_of_the_model(#[future(awt)] texts: App) {
    let piped = search(&json!({"search_pipeline": "best"}));
    let first = texts
        .done("POST /texts/_search?scroll=1m", piped.clone())
        .await;
    assert_eq!(order(&first), longest_first());
    let lines = format!("{{\"index\": \"texts\"}}\n{piped}\n{{\"index\": \"texts\"}}\n{piped}\n");
    let request = texts.server.post("/_msearch");
    let several: Value = request
        .content_type("application/x-ndjson")
        .text(lines)
        .await
        .json();
    for answer in several["responses"].as_array().expect("answers") {
        assert_eq!(order(answer), longest_first());
    }
    let later = "POST /texts/_plugins/_asynchronous_search?wait_for_completion_timeout=20s";
    let later = texts.done(later, piped).await;
    assert_eq!(order(&later["response"]), longest_first());
}

#[rstest]
#[tokio::test]
async fn a_search_whose_model_is_gone_is_refused(#[future(awt)] texts: App) {
    let gone = |ignored: bool| {
        let mut rerank = rerank("gone");
        rerank["rerank"]["ignore_failure"] = json!(ignored);
        search(&json!({"search_pipeline": {"response_processors": [rerank]}}))
    };
    let (status, answer) = texts.call("POST /texts/_search", Some(gone(false))).await;
    let expected = "Failed to find model with the provided model id: gone";
    assert_eq!((status, reason(&answer)), (404, expected));
    let answer = texts.done("POST /texts/_search", gone(true)).await;
    assert_eq!(answer["hits"]["hits"][0]["_id"], "short", "as it was");
}
