//! `_plugins/_notifications` (ADR 0194), with the answers of OpenSearch 3.10.1.

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use axum_test::TestServer;
use edgewit::node::Node;
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

const CONFIGS: &str = "/_plugins/_notifications/configs";

struct App {
    server: TestServer,
    data: TempDir,
}

#[fixture]
fn app() -> App {
    let data = tempfile::tempdir().expect("a directory");
    let server = TestServer::new(serve(&data));
    App { server, data }
}

fn serve(data: &TempDir) -> axum::Router {
    let catalog = Catalog::open(data.path()).expect("a catalog");
    let engine = Engine::new(Arc::new(catalog), data.path(), 15 << 20);
    let node = Node {
        data_dir: data.path().to_owned(),
        ..Node::default()
    };
    edgewit::app_with(Arc::new(engine), Arc::new(node))
}

impl App {
    async fn call(&self, request: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = Method::from_bytes(method.as_bytes()).expect("a method");
        let mut request = self.server.method(method, path);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let answer = request.await;
        let text = answer.text();
        let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (answer.status_code(), body)
    }

    async fn create(&self, id: &str) {
        let body = json!({"config_id": id, "config": hook("hook", "http://127.0.0.1:1/x")});
        let (status, answer) = self.call(&format!("POST {CONFIGS}"), Some(body)).await;
        assert_eq!((status, answer), (StatusCode::OK, json!({"config_id": id})));
    }
}

fn hook(name: &str, url: &str) -> Value {
    json!({"name": name, "config_type": "webhook", "webhook": {"url": url}})
}

#[rstest]
#[tokio::test]
async fn a_channel_is_made_changed_and_removed(app: App) {
    app.create("a").await;
    let one = format!("{CONFIGS}/a");
    let changed = json!({"config": hook("new", "http://127.0.0.1:1/y")});
    let (status, answer) = app.call(&format!("PUT {one}"), Some(changed)).await;
    assert_eq!(
        (status, answer),
        (StatusCode::OK, json!({"config_id": "a"}))
    );

    // Another process reads it from the disk.
    let app = App {
        server: TestServer::new(serve(&app.data)),
        data: app.data,
    };
    let (status, answer) = app.call(&format!("GET {one}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["total_hits"], 1);
    let config = &answer["config_list"][0]["config"];
    let expected = json!({"name": "new", "description": "", "config_type": "webhook", "is_enabled": true,
        "webhook": {"url": "http://127.0.0.1:1/y", "header_params": {}, "method": "POST"}});
    assert_eq!(config, &expected);

    let (status, answer) = app.call(&format!("DELETE {one}"), None).await;
    let gone = json!({"delete_response_list": {"a": "OK"}});
    assert_eq!((status, answer), (StatusCode::OK, gone));
    let (status, _) = app.call(&format!("GET {one}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[rstest]
#[tokio::test]
async fn an_id_is_made_for_a_channel_without_one(app: App) {
    let body = json!({"config": hook("hook", "http://127.0.0.1:1/")});
    let (status, answer) = app.call(&format!("POST {CONFIGS}"), Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["config_id"].as_str().map(str::len), Some(20));
}

#[rstest]
#[tokio::test]
async fn several_are_listed_and_removed_together(app: App) {
    for id in ["a", "b", "c"] {
        app.create(id).await;
    }
    let (_, answer) = app
        .call(
            &format!("GET {CONFIGS}?config_id_list=a,b&max_items=1"),
            None,
        )
        .await;
    assert_eq!(answer["total_hits"], 2);
    assert_eq!(answer["config_list"].as_array().map(Vec::len), Some(1));
    let (status, _) = app
        .call(&format!("DELETE {CONFIGS}?config_id_list=a,x"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = app
        .call(&format!("DELETE {CONFIGS}?config_id_list=a,b"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, answer) = app
        .call("GET /_plugins/_notifications/channels", None)
        .await;
    let left = json!([{"config_id": "c", "name": "hook", "description": "", "config_type": "webhook", "is_enabled": true}]);
    assert_eq!(answer["channel_list"], left);
}

#[rstest]
#[case::no_body("POST", None, 400, "parse_exception", "request body is required")]
#[case::no_config("POST", Some(json!({})), 400, "illegal_argument_exception", "config field absent")]
#[case::bad_id("POST", Some(json!({"config_id": "a b", "config": hook("h", "http://a.example/")})), 400,
    "illegal_argument_exception", "Invalid characters in id :  ")]
#[case::taken("POST", Some(json!({"config_id": "a", "config": hook("h", "http://a.example/")})), 409, "status_exception",
    "Document version conflict putting a in index .opensearch-notifications-config")]
#[case::missing("PUT", Some(json!({"config": hook("h", "http://a.example/")})), 404, "status_exception",
    "NotificationConfig gone not found")]
#[tokio::test]
async fn a_bad_request_is_refused_as_in_opensearch(
    app: App,
    #[case] method: &str,
    #[case] body: Option<Value>,
    #[case] code: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    app.create("a").await;
    let path = if method == "PUT" { "/gone" } else { "" };
    let (status, answer) = app.call(&format!("{method} {CONFIGS}{path}"), body).await;
    assert_eq!(status.as_u16(), code, "{answer}");
    assert_eq!(answer["error"]["type"], kind);
    assert_eq!(answer["error"]["reason"], reason);
}

#[rstest]
#[case::nothing_named(
    "DELETE /_plugins/_notifications/configs",
    "either config_id or config_id_list is required"
)]
#[case::unknown_parameter(
    "GET /_plugins/_notifications/configs?zz=1",
    "unrecognized parameter: [zz]"
)]
#[case::broken_json("PUT /_plugins/_notifications/configs/a", "request body is required")]
#[tokio::test]
async fn a_request_that_says_too_little_or_too_much_is_a_400(
    app: App,
    #[case] request: &str,
    #[case] reason: &str,
) {
    let (status, answer) = app.call(request, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(answer.to_string().contains(reason), "{answer}");
}

#[rstest]
#[tokio::test]
async fn the_types_are_listed(app: App) {
    let (_, answer) = app
        .call("GET /_plugins/_notifications/features", None)
        .await;
    let kinds = answer["allowed_config_type_list"].as_array();
    assert!(kinds.is_some_and(|kinds| kinds.contains(&json!("slack"))));
    assert_eq!(
        answer["plugin_features"],
        json!({"tooltip_support": "true"})
    );
}

#[rstest]
#[tokio::test]
async fn a_test_message_arrives(app: App, #[values("GET", "POST")] method: &str) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}/", listener.local_addr().expect("an address"));
    let (tell, told) = tokio::sync::oneshot::channel();
    let tell = Arc::new(std::sync::Mutex::new(Some(tell)));
    let sink = axum::Router::new().fallback(move |body: String| async move {
        let tell = tell.lock().expect("lock").take();
        tell.expect("one message").send(body).expect("heard");
    });
    tokio::spawn(async move { axum::serve(listener, sink).await });
    let body = json!({"config_id": "a", "config": hook("hook", &url)});
    app.call(&format!("POST {CONFIGS}"), Some(body)).await;

    let path = "/_plugins/_notifications/feature/test/a";
    let (status, answer) = app.call(&format!("{method} {path}"), None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["event_source"]["title"], "Test Message Title-a");
    let delivered = &answer["status_list"][0]["delivery_status"];
    assert_eq!(
        delivered,
        &json!({"status_code": "200", "status_text": "OK"})
    );
    let heard = told.await.expect("a message");
    assert_eq!(heard, "Test message content body for config id a");

    let (status, answer) = app
        .call(
            &format!("{method} /_plugins/_notifications/feature/test/x"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(answer["error"]["type"], "status_exception");
}

/// Every message reads the channels, so they cannot be of any size.
#[rstest]
#[tokio::test]
async fn all_channels_together_have_a_limit(app: App) {
    let create = format!("POST {CONFIGS}");
    let sized = |id: &str| {
        let mut config = hook("hook", "http://127.0.0.1:1/x");
        config["description"] = json!("x".repeat(6 << 20));
        json!({"config_id": id, "config": config})
    };
    let (status, _) = app.call(&create, Some(sized("a"))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, answer) = app.call(&create, Some(sized("b"))).await;
    let reason = "All channels together would have more than 10485760 bytes";
    assert_eq!(
        (status, &answer["error"]["reason"]),
        (StatusCode::BAD_REQUEST, &json!(reason))
    );
    app.create("small").await;
}
