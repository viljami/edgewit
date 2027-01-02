//! Making, changing, seeing and removing data sources.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{App, SOURCES};

fn refusal(kind: &str, details: &str) -> (u16, String, String) {
    (400, kind.to_owned(), details.to_owned())
}

#[tokio::test]
async fn a_source_is_made_changed_and_removed() {
    let app = App::bare().await;
    assert_eq!(app.ok(&format!("GET {SOURCES}"), None).await, json!([]));

    let source = app.source("prom", &json!({}));
    let (status, said) = app
        .call(&format!("POST {SOURCES}"), Some(source.clone()))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(said, json!("Created DataSource with name prom"));
    let mut shown = json!({
        "name": "prom", "description": "", "connector": "PROMETHEUS", "allowedRoles": [],
        "properties": {"prometheus.uri": app.url}, "resultIndex": "query_execution_result_prom",
        "status": "ACTIVE",
    });
    assert_eq!(
        app.ok(&format!("GET {SOURCES}"), None).await,
        json!([shown])
    );

    let patch = json!({"name": "prom", "description": "Pumps", "properties": {"a": "b"}});
    let said = app.ok(&format!("PATCH {SOURCES}"), Some(patch)).await;
    assert_eq!(said, json!("Updated DataSource with name prom"));
    shown["description"] = json!("Pumps");
    shown["properties"]["a"] = json!("b");
    let one = format!("GET {SOURCES}/prom");
    assert_eq!(app.ok(&one, None).await, shown);

    let said = app.ok(&format!("PUT {SOURCES}"), Some(source)).await;
    assert_eq!(said, json!("Updated DataSource with name prom"));
    shown["description"] = json!("");
    shown["properties"] = json!({"prometheus.uri": app.url});
    assert_eq!(app.ok(&one, None).await, shown);

    let (status, said) = app.call(&format!("DELETE {SOURCES}/prom"), None).await;
    assert_eq!((status, said), (StatusCode::NO_CONTENT, json!("")));
    assert_eq!(app.ok(&format!("GET {SOURCES}"), None).await, json!([]));
}

#[tokio::test]
async fn credentials_are_kept_and_never_shown() {
    use std::os::unix::fs::PermissionsExt as _;

    let app = App::bare().await;
    let login = json!({
        "prometheus.auth.type": "basicauth", "prometheus.auth.username": "test-user",
        "prometheus.auth.password": "changeme",
    });
    let source = app.source("basic", &login);
    app.ok(&format!("POST {SOURCES}"), Some(source)).await;

    let shown = app.ok(&format!("GET {SOURCES}"), None).await.to_string();
    assert!(shown.contains("basicauth"), "{shown}");
    assert!(
        !shown.contains("test-user") && !shown.contains("changeme"),
        "{shown}"
    );
    let dir = app.data.path().join("_ql");
    let mode = std::fs::metadata(&dir)
        .expect("a directory")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    let kept = std::fs::read_to_string(dir.join("datasources.json")).expect("a file");
    assert!(kept.contains("changeme"));
}

#[rstest]
#[case::taken(
    json!({}),
    "IllegalArgumentException",
    "A datasource already exists with name: prom"
)]
#[case::its_own_name(
    json!({"name": "@opensearch"}),
    "ActionRequestValidationException",
    "Validation Failed: 1: Not allowed to create datasource with name : @opensearch;"
)]
#[case::without_an_address(
    json!({"name": "x", "properties": {}}),
    "IllegalArgumentException",
    "Missing [prometheus.uri] fields in the connector properties."
)]
#[case::nobody_there(
    json!({"name": "x", "properties": {"prometheus.uri": "http://no.such.host.invalid"}}),
    "IllegalArgumentException",
    "Invalid URI in prometheus properties: no.such.host.invalid: Name or service not known"
)]
#[case::no_address(
    json!({"name": "x", "properties": {"prometheus.uri": "nonsense"}}),
    "IllegalArgumentException",
    "Invalid URI in prometheus properties: nonsense"
)]
#[case::a_file(
    json!({"name": "x", "properties": {"prometheus.uri": "file:///etc/passwd"}}),
    "IllegalArgumentException",
    "Invalid URI in prometheus properties: file:///etc/passwd"
)]
#[case::a_password_in_it(
    json!({"name": "x", "properties": {"prometheus.uri": "http://a:changeme@127.0.0.1"}}),
    "IllegalArgumentException",
    "Invalid URI in prometheus properties: it must not contain user information"
)]
#[case::on_the_link(
    json!({"name": "x", "properties": {"prometheus.uri": "http://169.254.169.254"}}),
    "IllegalArgumentException",
    "Disallowed hostname in the uri. Validate with plugins.query.datasources.uri.hosts.denylist config"
)]
#[case::alerts_nowhere(
    json!({"name": "x", "properties": {"prometheus.uri": "http://127.0.0.1", "alertmanager.uri": "nonsense"}}),
    "IllegalArgumentException",
    "Invalid URI in prometheus properties: nonsense"
)]
#[tokio::test]
async fn a_source_that_cannot_be_is_refused(
    #[case] change: Value,
    #[case] kind: &str,
    #[case] details: &str,
) {
    let app = App::start().await;
    let mut source = app.source("prom", &json!({}));
    for (name, value) in change.as_object().into_iter().flatten() {
        source[name] = value.clone();
    }

    let said = app.wrong(&format!("POST {SOURCES}"), Some(source)).await;

    assert_eq!(said, refusal(kind, details));
}

#[rstest]
#[case::nothing(None, "parse_exception", "request body is required")]
#[case::a_list(
    Some("[]"),
    "parsing_exception",
    "Failed to parse object: expecting token of type [START_OBJECT] but found [START_ARRAY]"
)]
#[case::an_unknown_field(
    Some(r#"{"nope": 1}"#),
    "illegal_argument_exception",
    "Unknown field: nope"
)]
#[tokio::test]
async fn a_body_that_says_something_else_is_refused(
    #[case] body: Option<&str>,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let app = App::bare().await;
    for method in ["POST", "PUT", "PATCH"] {
        let method = axum::http::Method::from_bytes(method.as_bytes()).expect("a method");
        let request = app.server.method(method, SOURCES);
        let request = request.content_type("application/json");
        let answer = request
            .bytes(body.unwrap_or_default().to_owned().into())
            .await;
        answer.assert_status(StatusCode::BAD_REQUEST);
        let error = &answer.json::<Value>()["error"];
        assert_eq!(
            (&error["type"], &error["reason"]),
            (&json!(kind), &json!(reason))
        );
    }
}

#[tokio::test]
async fn a_source_that_is_not_there_is_not_found() {
    let app = App::start().await;
    let change = Some(json!({"name": "nope", "description": "x"}));
    let whole = Some(app.source("nope", &json!({})));
    let (get, other) = (
        "DataSource with name nope doesn't exist.",
        "Datasource with name: nope doesn't exist",
    );
    for (request, body, details) in [
        (format!("GET {SOURCES}/nope"), None, get),
        (format!("PATCH {SOURCES}"), change, get),
        (format!("PUT {SOURCES}"), whole, other),
        (format!("DELETE {SOURCES}/nope"), None, other),
    ] {
        let expected = (
            404,
            "DataSourceNotFoundException".to_owned(),
            details.to_owned(),
        );
        assert_eq!(app.wrong(&request, body).await, expected);
    }
}

#[tokio::test]
async fn settings_limit_the_sources() {
    let app = App::start().await;
    let create = format!("POST {SOURCES}");
    let another = || Some(app.source("q", &json!({})));

    app.set("plugins.query.datasources.limit", json!(1)).await;
    let why = "domain concurrent datasources can not exceed 1";
    let said = app.wrong(&create, another()).await;
    assert_eq!(said, refusal("IllegalStateException", why));
    app.set("plugins.query.datasources.limit", Value::Null)
        .await;

    app.set(
        "plugins.query.datasources.uri.hosts.denylist",
        json!(["127.0.0.0/8"]),
    )
    .await;
    let why = "Disallowed hostname in the uri. Validate with plugins.query.datasources.uri.hosts.denylist config";
    let denied = refusal("IllegalArgumentException", why);
    assert_eq!(app.wrong(&create, another()).await, denied);
    app.heard();
    let query = Some(json!({"query": "source = prom.pump_pressure"}));
    assert_eq!(app.wrong("POST /_plugins/_ppl", query).await, denied);
    assert_eq!(app.heard().len(), 0);
    app.set("plugins.query.datasources.uri.hosts.denylist", Value::Null)
        .await;

    app.set("plugins.query.datasources.enabled", json!(false))
        .await;
    let why = "plugins.query.datasources.enabled setting is false";
    let off = refusal("OpenSearchStatusException", why);
    for (request, body) in [
        (create.clone(), another()),
        (format!("GET {SOURCES}"), None),
        (format!("GET {SOURCES}/prom"), None),
        (format!("PUT {SOURCES}"), another()),
        (format!("PATCH {SOURCES}"), another()),
        (format!("DELETE {SOURCES}/prom"), None),
    ] {
        assert_eq!(app.wrong(&request, body).await, off, "{request}");
    }
    app.set("plugins.query.datasources.enabled", Value::Null)
        .await;
    app.ok(&create, another()).await;
}
