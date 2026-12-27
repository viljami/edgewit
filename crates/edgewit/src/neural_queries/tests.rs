//! What models are asked for the `neural` queries of a search, and what the search is then.

use axum::{
    Json,
    body::Bytes,
    extract::Path,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use axum_test::TestServer;
use edgewit_core::catalog::Catalog;
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;

/// Answers a `_predict` with a vector that tells how it was asked for, and any other request with its body.
async fn predict(Path(model): Path<String>, headers: HeaderMap, body: Bytes) -> Response {
    let caller = headers.get("x-caller").and_then(|name| name.to_str().ok());
    let error = |status: StatusCode, kind: &str, reason: &str| {
        let error = json!({"error": {"type": kind, "reason": reason}});
        (status, Json(error)).into_response()
    };
    assert_eq!(headers["content-type"], "application/json");
    let asked: Value = serde_json::from_slice(&body).expect("a request");
    assert_eq!(asked["return_number"], true);
    match (model.as_str(), caller) {
        (_, None) => (StatusCode::UNAUTHORIZED, "who?").into_response(),
        ("none", _) => error(StatusCode::NOT_FOUND, "status_exception", NO_MODEL),
        ("no_key", _) => error(StatusCode::UNAUTHORIZED, "status_exception", "no such key"),
        ("secret", _) => error(StatusCode::FORBIDDEN, "security_exception", "no"),
        ("silent", _) => Json(json!({"inference_results": [{"output": [{}]}]})).into_response(),
        _ => {
            let vector = json!([model, asked["text_docs"]]);
            let results = json!([{"output": [{"data": vector}], "status_code": 200}]);
            Json(json!({"inference_results": results})).into_response()
        }
    }
}

/// Answers a `_predict` for words with a word that tells how it was asked for.
async fn words(Path(model): Path<String>, body: Bytes) -> Json<Value> {
    let asked: Value = serde_json::from_slice(&body).expect("a request");
    let response = if model == "silent" {
        json!({})
    } else {
        json!({"response": [{format!("{model}: {}", asked["text_docs"]): 1.5}]})
    };
    Json(json!({"inference_results": [{"output": [{"name": "response", "dataAsMap": response}]}]}))
}

/// A server whose index `i` has the default pipeline `p`, which gives queries of `v` the model `d`.
async fn server() -> (TestServer, TempDir) {
    let dir = tempfile::tempdir().expect("a directory");
    let catalog = Catalog::open(dir.path()).expect("a catalog");
    let engine = Engine::new(Arc::new(catalog), dir.path(), 15 << 20);
    let enricher = |model: &str| json!({"request_processors": [{"neural_query_enricher": {"neural_field_default_id": {"v": model}}}]});
    for (name, model) in [("p", "d"), ("q", "e")] {
        let pipelines = engine.search_pipelines();
        pipelines.put(name, enricher(model)).expect("a pipeline");
    }
    let engine = Arc::new(engine);
    let index = json!({"settings": {"index.search.default_pipeline": "p"}});
    let made = TestServer::new(crate::app(Arc::clone(&engine)));
    made.put("/i").json(&index).await.assert_status_ok();
    let router = Router::new()
        .route(
            "/_plugins/_ml/_predict/text_embedding/{model}",
            post(predict),
        )
        .route(
            "/_plugins/_ml/_predict/sparse_encoding/{model}",
            post(words),
        )
        .fallback(async |body: Bytes| body);
    let counter = Counter::of(&crate::node::Node::default());
    (TestServer::new(layer(router, engine, counter)), dir)
}

async fn sent(path: &str, body: &str) -> String {
    let (server, _dir) = server().await;
    let request = server.post(path).add_header("x-caller", "kirk");
    let answer = request.text(body).await;
    answer.assert_status_ok();
    answer.text()
}

/// The query that `body`, sent to `path`, has then.
async fn query(path: &str, body: &Value) -> Value {
    let changed = sent(path, &body.to_string()).await;
    let changed: Value = serde_json::from_str(&changed).expect("a search");
    changed["query"].clone()
}

#[rstest]
#[case::text(json!({"query_text": "x", "model_id": "a/b"}), json!(["a/b", ["x"]]))]
#[case::text_and_image(json!({"query_text": "x", "query_image": "aGk=", "model_id": "m"}), json!(["m", ["x", "aGk="]]))]
#[case::image(json!({"query_image": "aGk=", "model_id": "m"}), json!(["m", [null, "aGk="]]))]
#[tokio::test]
async fn a_search_gets_the_vector_of_its_text(#[case] neural: Value, #[case] vector: Value) {
    let found = query("/_search", &json!({"query": {"neural": {"v": neural}}})).await;
    assert_eq!(found, json!({"knn": {"v": {"k": 10, "vector": vector}}}));
}

#[tokio::test]
async fn each_query_gets_its_own_vector() {
    let on = |text: &str, model: &str| json!({"neural": {"v": {"query_text": text, "model_id": model, "k": 1}}});
    let mut outer = on("a", "m");
    outer["neural"]["v"]["filter"] = on("b", "n");
    let should = [outer, on("a", "n"), on("a", "m")];
    let found = query("/_search", &json!({"query": {"bool": {"should": should}}})).await;
    let nearest =
        |text: &str, model: &str| json!({"knn": {"v": {"k": 1, "vector": [model, [text]]}}});
    let mut outer = nearest("a", "m");
    outer["knn"]["v"]["filter"] = nearest("b", "n");
    let should = [outer, nearest("a", "n"), nearest("a", "m")];
    assert_eq!(found, json!({"bool": {"should": should}}));
}

#[rstest]
#[case::not_there("none", json!(["status_exception", "Failed to find model with the provided model id: none", 404]))]
#[case::no_key("no_key", json!(["status_exception", "no such key", 401]))]
#[case::not_allowed("secret", json!(["security_exception", "no", 403]))]
#[case::no_vector("silent", json!(["illegal_state_exception", "the model's answer has no vector: its connector needs a post_process_function that finds it", 500]))]
#[tokio::test]
async fn a_search_gets_why_there_is_no_vector(#[case] model: &str, #[case] expected: Value) {
    let body = json!({"query": {"neural": {"v": {"query_text": "x", "model_id": model}}}});
    let found = query("/_search", &body).await;
    assert_eq!(found, json!({"neural": {"_edgewit_refused": expected}}));
}

#[rstest]
#[case::default("/i/_search", json!({}), json!("d"))]
#[case::in_the_url("/i/_search?search_pipeline=q", json!({}), json!("e"))]
#[case::in_the_body("/i/_search", json!({"search_pipeline": "q"}), json!("e"))]
#[case::own("/i/_search", json!({"search_pipeline": {"request_processors": [{"neural_query_enricher": {"default_model_id": "f"}}]}}), json!("f"))]
#[tokio::test]
async fn the_pipeline_gives_the_model(
    #[case] path: &str,
    #[case] mut body: Value,
    #[case] model: Value,
) {
    body["query"] = json!({"neural": {"v": {"query_text": "x"}}});
    let found = query(path, &body).await;
    assert_eq!(found["knn"]["v"]["vector"], json!([model, ["x"]]));
}

#[tokio::test]
async fn a_search_gets_why_there_is_no_model() {
    let body = json!({"query": {"neural": {"w": {"query_text": "x"}}}});
    let reason = "model id must be provided in neural query or a default model id must be set in search request processor";
    let expected = json!(["illegal_argument_exception", reason, 400]);
    let found = query("/i/_search", &body).await;
    assert_eq!(found, json!({"neural": {"_edgewit_refused": expected}}));
}

#[tokio::test]
async fn each_search_of_a_msearch_is_changed() {
    let line = |text: &str| json!({"query": {"neural": {"v": {"query_text": text}}}}).to_string();
    let wrong = line("");
    let (one, two) = (line("one"), line("two"));
    let body = format!("{{}}\n{one}\n{{\"index\":\"i\"}}\n{two}\n{{\"index\":\"i\"}}\n{wrong}\n");
    let changed = sent("/_msearch?search_pipeline=q", &body).await;
    let lines: Vec<&str> = changed.split('\n').collect();
    assert!(lines[1].contains(r#"["e",["one"]]"#), "{changed}");
    assert!(lines[3].contains(r#"["e",["two"]]"#), "{changed}");
    // A search with a mistake gets its own answer.
    assert!(lines[5].contains("Either query_text or"), "{changed}");
    assert_eq!((lines[0], lines[6]), ("{}", ""));
    // The line before a search names its index, whose pipeline it has.
    let changed = sent("/_msearch", &body).await;
    let lines: Vec<&str> = changed.split('\n').collect();
    assert_eq!(lines[1], one, "there is no model");
    assert!(lines[3].contains(r#"["d",["two"]]"#), "{changed}");
    let changed = sent("/i/_msearch", &body).await;
    assert!(changed.contains(r#"["d",["one"]]"#), "{changed}");
}

#[tokio::test]
async fn a_caller_who_is_not_known_gets_the_answer_of_the_model() {
    let (server, _dir) = server().await;
    let body = json!({"query": {"neural": {"v": {"query_text": "x", "model_id": "m"}}}});
    for (path, body) in [
        ("/_search", body.to_string()),
        ("/_msearch", format!("{{}}\n{body}\n")),
    ] {
        let answer = server.post(path).text(body).await;
        answer.assert_status(StatusCode::UNAUTHORIZED);
        answer.assert_text("who?");
    }
}

/// The search reads its pipeline too, and refuses it as it does for any other query.
#[rstest]
#[case::not_there("/_search?search_pipeline=z", "")]
#[case::wrong("/_search", r#", "search_pipeline": {"request_processors": 1}"#)]
#[tokio::test]
async fn a_wrong_pipeline_is_left_to_the_search(#[case] path: &str, #[case] pipeline: &str) {
    let body = format!(r#"{{ "query": {{"neural": {{"v": {{"query_text": "x"}}}}}}{pipeline} }}"#);
    assert_eq!(sent(path, &body).await, body);
}

#[tokio::test]
async fn other_requests_pass_as_they_are() {
    let with = r#"{ "query": {"neural": {"v": {"query_text": "x", "model_id": "m"}}} }"#;
    assert_eq!(sent("/i/_bulk", with).await, with);
    for body in [
        "",
        r#"{ "query": {"term": {"neural": 1}} }"#,
        r#"{ "query": {"neural": {"v": {"query_text": "x"}}} }"#,
        r#"{ "query": {"neural": {"v": {"zork": 1}}} }"#,
        r#"{ "query": {"neural": "#,
    ] {
        assert_eq!(sent("/_search", body).await, body);
    }
}

/// The query with `params` for `path`, and its words then, or why there are none.
async fn sparse(path: &str, params: Value) -> Value {
    let query = query(path, &json!({"query": {"neural_sparse": {"v": params}}})).await;
    let query = &query["neural_sparse"];
    if query["v"]["query_text"].is_null() {
        return query["_edgewit_refused"].clone();
    }
    assert_eq!(query["v"]["query_text"], "x", "{query}");
    query["v"]["query_tokens"].clone()
}

#[rstest]
#[case::own_model("/_search", json!({"model_id": "m"}), json!({"m: [\"x\"]": 1.5}))]
#[case::model_of_the_pipeline("/i/_search", json!({}), json!({"d: [\"x\"]": 1.5}))]
#[case::by_an_analyzer("/_search", json!({"analyzer": "a"}), json!(null))]
#[case::own_words("/_search", json!({"query_tokens": {"y": 1}, "model_id": "m"}), json!({"y": 1}))]
#[case::own_words_with_a_pipeline("/i/_search", json!({"query_tokens": {"y": 1}}), json!({"y": 1}))]
#[case::no_words("/_search", json!({"model_id": "silent"}), json!([
    "illegal_argument_exception",
    "The model response is missing the required 'response' key. Ensure the model returns: {\"response\": [{\"token\": \
     weight, ...}, ...]}. For remote models, check the connector's post_process_function.",
    400
]))]
#[case::two_ways("/i/_search", json!({"analyzer": "a"}), json!([
    "illegal_argument_exception",
    "Cannot use both [model_id: d] and [analyzer: a] for neural sparse query tokenization. Specify only one tokenization \
     method. These parameters can be set either in the query or through the neural_query_enricher search processor.",
    400
]))]
#[tokio::test]
async fn a_search_gets_the_words_of_its_text(
    #[case] path: &str,
    #[case] mut params: Value,
    #[case] words: Value,
) {
    params["query_text"] = json!("x");
    assert_eq!(sparse(path, params).await, words);
}

#[tokio::test]
async fn a_search_for_words_and_one_for_a_vector_ask_apart() {
    let params = json!({"query_text": "x", "model_id": "m"});
    let should = json!([{"neural": {"v": params}}, {"neural_sparse": {"v": params}}]);
    let found = query("/_search", &json!({"query": {"bool": {"should": should}}})).await;
    let should = &found["bool"]["should"];
    assert_eq!(should[0]["knn"]["v"]["vector"], json!(["m", ["x"]]));
    let words = &should[1]["neural_sparse"]["v"]["query_tokens"];
    assert_eq!(*words, json!({"m: [\"x\"]": 1.5}));
}
