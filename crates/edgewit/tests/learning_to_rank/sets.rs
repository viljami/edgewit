//! Sets that grow, the models made of them, and elements that are tried first.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use super::{App, app, from};

fn feature(name: &str) -> Value {
    json!({"name": name, "template": from(1, &json!(1))})
}

#[rstest]
#[tokio::test]
async fn a_set_grows_by_features_of_the_body_and_the_store(#[future(awt)] app: App) {
    let more = json!({"features": [feature("three")]});
    let grown = app
        .ok("POST /_ltr/_featureset/s/_addfeatures", Some(more))
        .await;
    assert_eq!(grown["_version"], 2);
    let taken = app
        .refused("POST /_ltr/_featureset/s/_addfeatures/one", None)
        .await;
    assert_eq!(taken.0, 400, "{}", taken.1);
    let path = "POST /_ltr/_featureset/s/_addfeatures/o*?merge=true";
    app.ok(path, None).await;
    assert_eq!(app.features().await, ["one", "two", "three"]);
    let (status, made) = app
        .call("POST /_ltr/_featureset/new/_addfeatures/*", None)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
}

#[rstest]
#[case::nothing("", None, "none provided")]
#[case::both("/one", Some(json!({"features": [feature("x")]})), "not both")]
#[case::none_found("/zork", None, "The feature query [zork] returned no features")]
#[case::no_prefix("/n", None, "The feature query [n] returned no features")]
#[case::merge("?merge=zork", Some(json!({"features": [feature("x")]})), "zork")]
#[tokio::test]
async fn a_set_does_not_grow_by_nothing(
    #[future(awt)] app: App,
    #[case] query: &str,
    #[case] body: Option<Value>,
    #[case] reason: &str,
) {
    let path = format!("POST /_ltr/_featureset/s/_addfeatures{query}");
    let refused = app.refused(&path, body).await;
    assert_eq!(refused.0, 400, "{}", refused.1);
    assert!(refused.1.contains(reason), "{}", refused.1);
    assert_eq!(app.features().await, ["one", "two"]);
}

#[rstest]
#[tokio::test]
async fn a_model_is_made_once_of_a_version_of_a_set(#[future(awt)] app: App) {
    for (version, reason) in [
        (
            "2",
            "Stored feature set [s] has version [1] but [2] was expected.",
        ),
        ("0", "version must be a strictly positive long value"),
        (
            "x",
            "Failed to parse long parameter [version] with value [x]",
        ),
    ] {
        let (status, refused) = app.model(&json!({}), &format!("?version={version}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(refused["error"]["reason"], reason);
    }
    assert_eq!(app.model(&json!({}), "").await.0, StatusCode::CREATED);
    let (status, taken) = app.model(&json!({}), "").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    let reason = "Element of type [model] are not updatable, please create a new one instead.";
    assert_eq!(taken["error"]["reason"], reason);
    let model = app.ok("GET /_ltr/_model/m", None).await;
    let model = json!({"model": model["_source"]["model"]});
    let refused = app.refused("POST /_ltr/_model/m", Some(model)).await;
    assert_eq!(refused, (405, reason.to_owned()));
}

/// The parameter `much` is a boost, so a word there makes the search fail.
#[rstest]
#[case::good(json!({"much": 1}), "films", StatusCode::CREATED)]
#[case::another_value(json!({"much": "zork"}), "films", StatusCode::BAD_REQUEST)]
#[case::no_value(json!({}), "films", StatusCode::BAD_REQUEST)]
#[case::no_index(json!({"much": 1}), "zork", StatusCode::BAD_REQUEST)]
#[tokio::test]
async fn a_model_is_tried_before_it_is_kept(
    #[future(awt)] app: App,
    #[case] params: Value,
    #[case] index: &str,
    #[case] expected: StatusCode,
) {
    let trial = json!({"validation": {"index": index, "params": params}});
    let (status, answer) = app.model(&trial, "").await;
    assert_eq!(status, expected, "{answer}");
    let (read, _) = app.call("GET /_ltr/_model/m", None).await;
    assert_eq!(read.is_success(), expected.is_success());
}
