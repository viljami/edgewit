//! `GET` and `PUT /{index}/_settings` for the standard settings, as OpenSearch 3.10.1 answers them (T-144).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-settings/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/update-settings/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    index::{changing_cluster, delete_index_quietly, put_index, unique_name},
    response::get,
};
use edgewit_e2e::base_url;

/// `PUT /{expr}/_settings` with a raw body: the status and the JSON answer. A replica change turns the cluster yellow
/// or green, so it holds [`changing_cluster`].
async fn put_settings(expr: &str, body: &str) -> (StatusCode, Value) {
    let _changing = changing_cluster().await;
    let response = reqwest::Client::new()
        .put(format!("{}/{expr}/_settings", base_url()))
        .header("content-type", "application/json")
        .body(body.to_owned())
        .send()
        .await
        .unwrap();
    (response.status(), response.json().await.unwrap())
}

async fn get_settings(expr: &str) -> (StatusCode, Value) {
    let response = get(&format!("/{expr}/_settings")).await;
    (response.status(), response.json().await.unwrap())
}

/// `settings.index` of `name` in a `GET _settings` body, without the values that differ on every run.
fn stable(body: &Value, name: &str) -> Value {
    let mut index = body[name]["settings"]["index"].clone();
    let object = index.as_object_mut().unwrap();
    for key in ["creation_date", "uuid", "provided_name"] {
        assert!(object.remove(key).is_some(), "{key} in {body}");
    }
    index
}

async fn create(name: &str, body: Option<&Value>) {
    assert_eq!(
        put_index(name, body).await.status(),
        StatusCode::OK,
        "PUT /{name}"
    );
}

#[tokio::test]
async fn settings_api_changes_and_resets_dynamic_settings() {
    let a = unique_name("settings-a");
    let b = unique_name("settings-b");
    create(&a, Some(&json!({"settings": {"number_of_replicas": 0}}))).await;
    create(&b, None).await;
    let acknowledged = (StatusCode::OK, json!({"acknowledged": true}));

    assert_eq!(
        put_settings(&a, r#"{"index":{"refresh_interval":"5s"}}"#).await,
        acknowledged
    );
    assert_eq!(
        put_settings(&a, r#"{"settings":{"number_of_replicas":1}}"#).await,
        acknowledged
    );
    let (status, body) = get_settings(&a).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        stable(&body, &a),
        json!({
            "number_of_replicas": "1", "number_of_shards": "1", "refresh_interval": "5s",
            "replication": {"type": "DOCUMENT"}, "version": {"created": "137317927"}
        })
    );

    assert_eq!(
        put_settings(&a, r#"{"refresh_interval":null}"#).await,
        acknowledged
    );
    let both = format!("{a},{b}");
    assert_eq!(
        put_settings(&both, r#"{"number_of_replicas":"0"}"#).await,
        acknowledged
    );
    let (status, body) = get_settings(&both).await;

    delete_index_quietly(&a).await;
    delete_index_quietly(&b).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_object().unwrap().len(), 2, "{body}");
    for name in [&a, &b] {
        assert_eq!(
            stable(&body, name),
            json!({
                "number_of_replicas": "0", "number_of_shards": "1",
                "replication": {"type": "DOCUMENT"}, "version": {"created": "137317927"}
            }),
            "{name}"
        );
    }
}

#[tokio::test]
async fn settings_api_refuses_what_opensearch_refuses() {
    let a = unique_name("settings-refused");
    create(&a, None).await;
    let (_, created) = get_settings(&a).await;
    let uuid = created[&a]["settings"]["index"]["uuid"]
        .as_str()
        .unwrap()
        .to_owned();
    let fixed = format!(
        "Can't update non dynamic settings [[index.number_of_shards]] for open indices [[{a}/{uuid}]]"
    );
    let unknown = "unknown setting [index.x] please check that any required plugins are installed, or check the \
                   breaking changes documentation for removed settings";
    let cases = [
        (
            r#"{"index.number_of_shards":2}"#,
            "illegal_argument_exception",
            fixed.as_str(),
        ),
        (
            r#"{"index.number_of_shards":1}"#,
            "illegal_argument_exception",
            fixed.as_str(),
        ),
        ("", "parse_exception", "request body is required"),
        (
            "{}",
            "action_request_validation_exception",
            "Validation Failed: 1: no settings to update;",
        ),
        (
            r#"{"settings":{}}"#,
            "action_request_validation_exception",
            "Validation Failed: 1: no settings to update;",
        ),
        (
            r#"{"number_of_replicas":-1}"#,
            "illegal_argument_exception",
            "Failed to parse value [-1] for setting [index.number_of_replicas] must be >= 0",
        ),
        (r#"{"x":1}"#, "settings_exception", unknown),
    ];
    let mut answers = Vec::new();
    for (body, _, _) in &cases {
        answers.push(put_settings(&a, body).await);
    }
    let (status, after) = get_settings(&a).await;
    delete_index_quietly(&a).await;

    for ((body, kind, reason), (status, answer)) in cases.iter().zip(answers) {
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert_eq!(answer["error"]["type"], *kind, "{body}: {answer}");
        assert_eq!(answer["error"]["reason"], *reason, "{body}: {answer}");
    }
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after, created, "a refused change changes nothing");
}

#[tokio::test]
async fn settings_api_on_a_missing_index_is_404() {
    let missing = unique_name("settings-missing");
    for (status, body) in [
        put_settings(&missing, r#"{"refresh_interval":"2s"}"#).await,
        get_settings(&missing).await,
    ] {
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"]["type"], "index_not_found_exception");
        assert_eq!(
            body["error"]["reason"],
            format!("no such index [{missing}]")
        );
    }
}

#[tokio::test]
async fn settings_api_keeps_the_replication_type_given_at_creation() {
    let segment = unique_name("settings-segrep");
    let refused = unique_name("settings-segrep-refused");
    create(
        &segment,
        Some(&json!({"settings": {"index.replication.type": "SEGMENT", "number_of_replicas": 0}})),
    )
    .await;
    let (_, created) = get_settings(&segment).await;
    let uuid = created[&segment]["settings"]["index"]["uuid"]
        .as_str()
        .unwrap()
        .to_owned();
    let changed = put_settings(&segment, r#"{"index.replication.type":"DOCUMENT"}"#).await;
    let lower_case = put_index(
        &refused,
        Some(&json!({"settings": {"replication.type": "segment"}})),
    )
    .await;
    let lower_case = (
        lower_case.status(),
        lower_case.json::<Value>().await.unwrap(),
    );
    delete_index_quietly(&segment).await;
    delete_index_quietly(&refused).await;

    assert_eq!(
        stable(&created, &segment),
        json!({
            "number_of_replicas": "0", "number_of_shards": "1",
            "replication": {"type": "SEGMENT"}, "version": {"created": "137317927"}
        })
    );
    assert_eq!(changed.0, StatusCode::BAD_REQUEST, "{}", changed.1);
    assert_eq!(changed.1["error"]["type"], "illegal_argument_exception");
    assert_eq!(
        changed.1["error"]["reason"],
        format!(
            "Can't update non dynamic settings [[index.replication.type]] for open indices [[{segment}/{uuid}]]"
        )
    );
    assert_eq!(lower_case.0, StatusCode::BAD_REQUEST, "{}", lower_case.1);
    assert_eq!(lower_case.1["error"]["type"], "illegal_argument_exception");
    assert_eq!(
        lower_case.1["error"]["reason"],
        "Could not parse ReplicationStrategy for [segment]"
    );
}
