//! Who may read the metrics of a data source (ADR 0513): its `allowedRoles` say, and no permission on indices.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::Teams;

/// A server whose every metric has the label `job` and no values.
async fn empty() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("an address"));
    let labels = axum::Json(json!({"status": "success", "data": ["job"]}));
    let values =
        axum::Json(json!({"status": "success", "data": {"resultType": "matrix", "result": []}}));
    let server = axum::Router::new()
        .route("/api/v1/labels", axum::routing::get(labels))
        .route("/api/v1/query_range", axum::routing::get(values));
    tokio::spawn(async move { axum::serve(listener, server).await });
    url
}

const DIRECT: &str = "GET /_plugins/_directquery/_resources/prom/api/v1/labels";

#[rstest]
#[case::a_role_of_the_user("ann", json!(["worker"]), true)]
#[case::one_of_several("ann", json!(["other", "worker"]), true)]
#[case::another_role("ann", json!(["other"]), false)]
#[case::nobody("ann", json!([]), false)]
#[case::an_administrator("admin", json!([]), true)]
#[tokio::test]
async fn a_source_names_the_roles_that_may_read_it(
    #[case] user: &str,
    #[case] roles: Value,
    #[case] may: bool,
) {
    let teams = Teams::start().await;
    let source = json!({
        "name": "prom", "connector": "prometheus", "allowedRoles": roles,
        "properties": {"prometheus.uri": empty().await},
    });
    let create = "POST /_plugins/_query/_datasources";
    teams.ok("admin", create, Some(source)).await;

    for query in [
        "source = prom.up",
        "describe prom.up",
        "source = prom.query_range('up', 1, 2, 3)",
    ] {
        let body = Some(json!({"query": query}));
        let (status, answer) = teams.call(user, "POST /_plugins/_ppl", body).await;
        assert_eq!(status, if may { 200 } else { 403 }, "{query}: {answer}");
        if !may {
            let why = answer["error"]["details"].as_str().expect("a text");
            let start = "User is not authorized to access datasource prom.";
            assert!(why.starts_with(start), "{why}");
        }
    }
    let (status, answer) = teams.call(user, DIRECT, None).await;
    assert_eq!(status, if may { 200 } else { 403 }, "{answer}");
}

/// A name whose first part is no source is an index, and so is one of several names.
#[tokio::test]
async fn other_names_need_the_right_to_read_an_index() {
    let teams = Teams::start().await;

    for query in [
        "source = prom.up",
        "source = logs, prom.up",
        "describe prom.up",
    ] {
        let body = Some(json!({"query": query}));
        let (status, _) = teams.call("ann", "POST /_plugins/_ppl", body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{query}");
    }
}
