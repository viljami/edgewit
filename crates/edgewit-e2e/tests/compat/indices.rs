//! `PUT /{index}` and `GET /{index}` errors for one exact name.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-index/>
//!
//! Only the error fields the task specifies are asserted: OpenSearch also sends `index_uuid` and `resource.*`, which
//! Edgewit does not promise yet, so a whole-body snapshot would over-specify.

use reqwest::{Response, StatusCode};
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, put_index, unique_name},
    response::{assert_json_content_type, get},
};

/// With the default of one replica the single-node oracle turns yellow, which other compat tests would see.
fn green_settings() -> Value {
    json!({"settings": {"number_of_replicas": 0}})
}

async fn error_body(response: Response, status: StatusCode) -> Value {
    assert_eq!(response.status(), status);
    assert_json_content_type(&response);
    response.json().await.unwrap()
}

fn assert_error(body: &Value, error_type: &str, reason: &str, index: &str, status: u16) {
    assert_eq!(body["status"], status, "{body}");
    for (what, error) in [
        ("error", &body["error"]),
        ("root_cause[0]", &body["error"]["root_cause"][0]),
    ] {
        assert_eq!(error["type"], error_type, "{what} in {body}");
        assert_eq!(error["reason"], reason, "{what} in {body}");
        assert_eq!(error["index"], index, "{what} in {body}");
    }
}

#[tokio::test]
async fn t040_ac3_put_existing_index_is_resource_already_exists() {
    let name = unique_name("t040-ac3");
    assert_eq!(
        put_index(&name, Some(&green_settings())).await.status(),
        StatusCode::OK
    );
    let got: Value = get(&format!("/{name}")).await.json().await.unwrap();
    let uuid = got[&name]["settings"]["index"]["uuid"]
        .as_str()
        .unwrap_or_else(|| panic!("no settings.index.uuid in {got}"))
        .to_owned();

    let response = put_index(&name, None).await;

    let body = error_body(response, StatusCode::BAD_REQUEST).await;
    delete_index_quietly(&name).await;
    assert_error(
        &body,
        "resource_already_exists_exception",
        &format!("index [{name}/{uuid}] already exists"),
        &name,
        400,
    );
}

#[tokio::test]
async fn t040_ac11_get_missing_index_is_index_not_found() {
    let name = format!("{}-missing", unique_name("t040-ac11"));

    let response = get(&format!("/{name}")).await;

    let body = error_body(response, StatusCode::NOT_FOUND).await;
    assert_error(
        &body,
        "index_not_found_exception",
        &format!("no such index [{name}]"),
        &name,
        404,
    );
}
