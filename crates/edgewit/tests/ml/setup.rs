//! A node that trusts a model server of this process.

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, Method},
    response::{IntoResponse as _, Response},
    routing::post,
};
use axum_test::TestServer;
use edgewit::{
    config,
    detectors::job,
    forward::run::Source,
    ml::{Ml, containers::retention},
    node::Node,
    nodes::neural_stats::Counter,
};
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::fixture;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{CONNECTORS, MODELS};

/// What the model server was sent.
pub type Heard = Arc<Mutex<Vec<(HeaderMap, Value)>>>;

pub struct App {
    pub server: TestServer,
    pub data: TempDir,
    /// The URL of the model server.
    pub url: String,
    pub heard: Heard,
}

/// Embeds each text as its length.
async fn embeddings(
    State(heard): State<Heard>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    let texts = body["input"].as_array().cloned().unwrap_or_default();
    heard.lock().expect("a lock").push((headers, body));
    let data = texts.iter().enumerate().map(|(index, text)| {
        let length = text.as_str().map_or(0, str::len);
        json!({"index": index, "embedding": [length, 0.5, -1.25]})
    });
    Json(json!({"data": data.collect::<Vec<Value>>()}))
}

/// Scores each text by its length, the last one first.
async fn scores(
    State(heard): State<Heard>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    let texts = body["documents"].as_array().cloned().unwrap_or_default();
    heard.lock().expect("a lock").push((headers, body));
    let results = texts.iter().enumerate().rev().map(|(index, text)| {
        json!({"index": index, "relevance_score": text.as_str().map_or(0, str::len)})
    });
    Json(json!({"results": results.collect::<Vec<Value>>()}))
}

/// Says what it was told.
async fn echo(
    State(heard): State<Heard>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    heard.lock().expect("a lock").push((headers, body.clone()));
    Json(json!({"got": body}))
}

/// Answers in a chat: with how many messages there are, or with an error when the last one says so.
async fn chat(
    State(heard): State<Heard>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    let count = body["messages"].as_array().map_or(0, Vec::len);
    let is_refused = body.to_string().contains("too much");
    heard.lock().expect("a lock").push((headers, body));
    if is_refused {
        return Json(json!({"error": {"message": "That is too much."}}));
    }
    let answer = json!({"role": "assistant", "content": format!("{count} messages")});
    Json(json!({"choices": [{"message": answer}]}))
}

/// The answer of [`agent`], bit by bit when it is asked for that.
async fn agent_server(
    State(heard): State<Heard>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let is_streamed = body["stream"] == true;
    let answer = agent(&heard, headers, body);
    if is_streamed {
        return crate::stream::events(&answer).into_response();
    }
    Json(answer).into_response()
}

/// Answers an agent that plans, or one that uses tools: calls the tool that the question names, such as `CALL find {"a":1}`, and then says what it brought.
fn agent(heard: &Heard, headers: HeaderMap, body: Value) -> Value {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    heard.lock().expect("a lock").push((headers, body));
    let last = messages.last().cloned().unwrap_or_default();
    let text = last["content"].as_str().unwrap_or_default();
    if let Some((_, query)) = text.split_once("Question: WRITE ") {
        let query = query.lines().next().unwrap_or_default();
        let message = json!({"role": "assistant", "content": query});
        return json!({"choices": [{"message": message}]});
    }
    if let Some((_, objective)) = text.split_once("Objective: ```") {
        // It plans: the objective is the only step, and what comes of it the answer.
        let (step, _) = objective.split_once("```").expect("an objective");
        let result = text.split("<step-1-result>\n").nth(1);
        let result = result
            .and_then(|rest| rest.lines().next())
            .unwrap_or_default();
        let plan = json!({"steps": [step], "result": result}).to_string();
        let message = json!({"role": "assistant", "content": plan});
        let usage = json!({"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12});
        return json!({"choices": [{"message": message}], "usage": usage});
    }
    let (message, end) = match text.strip_prefix("CALL ") {
        Some(call) if last["role"] == "user" => {
            let (name, input) = call.split_once(' ').unwrap_or((call, "{}"));
            let call = json!({"id": "c1", "type": "function", "function": {"name": name, "arguments": input}});
            (
                json!({"role": "assistant", "content": null, "tool_calls": [call]}),
                "tool_calls",
            )
        }
        _ => (
            json!({"role": "assistant", "content": format!("SAID {text}")}),
            "stop",
        ),
    };
    let usage = json!({"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12});
    json!({"choices": [{"message": message, "finish_reason": end}], "usage": usage})
}

pub fn serve(data: &TempDir) -> TestServer {
    serve_with(data, &config::ml::Ml::default())
}

pub fn serve_with(data: &TempDir, config: &config::ml::Ml) -> TestServer {
    let catalog = Catalog::open(data.path()).expect("a catalog");
    let engine = Engine::new(Arc::new(catalog), data.path(), 15 << 20);
    engine.recover().expect("recover");
    let node = Node {
        data_dir: data.path().to_owned(),
        ml: Arc::new(Ml::new(config).expect("settings that work")),
        ..Node::default()
    };
    let engine = Arc::new(engine);
    let counter = Counter::of(&node);
    let node = Arc::new(node);
    let app = edgewit::app_with(Arc::clone(&engine), Arc::clone(&node));
    let source = Source {
        engine: Arc::clone(&engine),
        node,
        cluster: None,
    };
    retention::job::start(source.clone());
    // It also lets the node ask itself.
    job::start(source, app.clone());
    let app = edgewit::neural_queries::layer(app, engine, counter);
    TestServer::new(edgewit::search_templates::layer(app))
}

/// A node that trusts the model server.
#[fixture]
pub async fn app() -> App {
    let heard = Heard::default();
    let models = Router::new()
        .route("/embeddings", post(embeddings))
        .route("/rerank", post(scores))
        .route("/echo", post(echo))
        .route("/chat", post(chat))
        .route("/agent", post(agent_server))
        .route("/remember", post(crate::remembering::remember))
        .with_state(Arc::clone(&heard));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("an address").port();
    tokio::spawn(async move { axum::serve(listener, models).await });
    let data = tempfile::tempdir().expect("a directory");
    let app = App {
        server: serve(&data),
        data,
        url: format!("http://127.0.0.1:{port}/embeddings"),
        heard,
    };
    let settings = json!({"transient": {
        "plugins.ml_commons.trusted_connector_endpoints_regex": ["http://127\\.0\\.0\\.1:.*"],
        "plugins.ml_commons.connector.private_ip_enabled": true,
    }});
    app.done("PUT /_cluster/settings", settings).await;
    app
}

impl App {
    pub async fn call(&self, request: &str, body: Option<Value>) -> (u16, Value) {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = Method::from_bytes(method.as_bytes()).expect("a method");
        let mut request = self.server.method(method, path);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let answer = request.await;
        let text = answer.text();
        let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (answer.status_code().as_u16(), body)
    }

    /// The answer of a request that works.
    pub async fn done(&self, request: &str, body: Value) -> Value {
        let (status, answer) = self.call(request, Some(body)).await;
        assert_eq!(status, 200, "{request}: {answer}");
        answer
    }

    pub async fn seen(&self, path: &str) -> Value {
        let (status, answer) = self.call(&format!("GET {path}"), None).await;
        assert_eq!(status, 200, "{path}: {answer}");
        answer
    }

    pub fn connector(&self) -> Value {
        json!({
            "name": "embedder", "description": "Embeds", "version": 1, "protocol": "http",
            "parameters": {"model": "small"},
            "credential": {"key": "test-token"},
            "actions": [{
                "action_type": "predict", "method": "POST", "url": self.url,
                "headers": {"Authorization": "Bearer ${credential.key}"},
                "request_body": "{\"input\": ${parameters.input}, \"model\": \"${parameters.model}\"}",
                "pre_process_function": "connector.pre_process.openai.embedding",
                "post_process_function": "connector.post_process.openai.embedding",
            }],
        })
    }

    /// Makes the connector `c`, and the model `m` that uses it.
    pub async fn model(&self) {
        self.model_of("m", ("c", self.connector())).await;
    }

    /// Makes `connector` with the id `id`, and the model `name` that uses it.
    pub async fn model_of(&self, name: &str, (id, mut connector): (&str, Value)) {
        connector["connector_id"] = json!(id);
        self.done(&format!("POST {CONNECTORS}/_create"), connector)
            .await;
        let model =
            json!({"name": name, "model_id": name, "function_name": "remote", "connector_id": id});
        self.done(&format!("POST {MODELS}/_register"), model).await;
    }
}

pub fn reason(answer: &Value) -> &str {
    answer["error"]["reason"].as_str().unwrap_or_default()
}
