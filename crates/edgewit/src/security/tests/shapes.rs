//! `indexed_shape` (ADR 0199): a query takes a shape only from a document, and a field, that the caller may read.

use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum_test::TestServer;
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    Fixture,
    restricted::{admin, people},
};

/// The index `people` of `restricted.rs`, whose documents 11 (kirk's) and 12 (spock's) have an `area`, and an `ssn` that is
/// one too; and the index `secret` with an area.
async fn areas() -> (Fixture, (HeaderName, HeaderValue)) {
    let (fixture, kirk) = people().await;
    let server = &fixture.server;
    let mapping =
        json!({"properties": {"area": {"type": "geo_shape"}, "at": {"type": "geo_point"}}});
    admin(server, "PUT", "/people/_mapping", &mapping).await;
    let square = "POLYGON ((0 0, 9 0, 9 9, 0 9, 0 0))";
    for (path, owner) in [
        ("people/_doc/11", "kirk"),
        ("people/_doc/12", "spock"),
        ("secret/_doc/1", "kirk"),
    ] {
        let body = json!({"owner": owner, "area": square, "ssn": square, "at": [1, 1]});
        admin(server, "PUT", &format!("/{path}?refresh=true"), &body).await;
    }
    (fixture, kirk)
}

fn query(index: &str, id: &str, path: &str) -> Value {
    let place = json!({"index": index, "id": id, "path": path});
    json!({"query": {"geo_shape": {"at": {"indexed_shape": place}}}})
}

async fn search(
    server: &TestServer,
    login: &(HeaderName, HeaderValue),
    body: &Value,
) -> (StatusCode, Value) {
    let (name, value) = login.clone();
    let answer = server
        .post("/people/_search")
        .add_header(name, value)
        .json(body)
        .await;
    (answer.status_code(), answer.json())
}

#[tokio::test]
async fn a_shape_comes_from_a_document_that_the_caller_reads() {
    let (fixture, kirk) = areas().await;
    let (status, answer) = search(&fixture.server, &kirk, &query("people", "11", "area")).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["hits"]["total"]["value"], 1);
    assert_eq!(answer["hits"]["hits"][0]["_id"], "11");
}

#[rstest]
#[case::document_of_another(
    query("people", "12", "area"),
    StatusCode::BAD_REQUEST,
    "Shape with ID [12] not found"
)]
#[case::hidden_field(
    query("people", "11", "ssn"),
    StatusCode::INTERNAL_SERVER_ERROR,
    "Shape with name [11] found but missing ssn field"
)]
#[case::other_index(
    query("secret", "1", "area"),
    StatusCode::FORBIDDEN,
    "no permissions for [indices:data/read/get]"
)]
#[tokio::test]
async fn a_shape_that_the_caller_may_not_read_is_refused(
    #[case] body: Value,
    #[case] status: StatusCode,
    #[case] reason: &str,
) {
    let (fixture, kirk) = areas().await;
    let (answered, answer) = search(&fixture.server, &kirk, &body).await;
    assert_eq!(answered, status, "{answer}");
    let given = answer["error"]["reason"].as_str().unwrap();
    assert!(given.starts_with(reason), "{given}");
}

#[tokio::test]
async fn an_unknown_caller_is_asked_for_credentials() {
    let (fixture, _) = areas().await;
    let answer = fixture
        .server
        .post("/people/_search")
        .json(&query("people", "11", "area"))
        .await;
    answer.assert_status(StatusCode::UNAUTHORIZED);
    assert!(answer.maybe_header(header::WWW_AUTHENTICATE).is_some());
}

/// A browser asks for the icon without the user's password.
#[tokio::test]
async fn the_icon_is_open_to_everyone() {
    let (fixture, _) = areas().await;
    let answer = fixture.server.get("/favicon.ico").await;
    answer.assert_status_ok();
    assert_eq!(answer.header(header::CONTENT_TYPE), "image/x-icon");
}
