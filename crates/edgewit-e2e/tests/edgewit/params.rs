//! An unknown query parameter on every M2 route is OpenSearch's 400, and the request changes nothing.

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::index::{delete_index_quietly, get_index, put_index, unique_name};
use edgewit_e2e::base_url;

#[tokio::test]
async fn index_routes_reject_unknown_parameter_and_change_nothing() {
    let name = unique_name("params-reject");
    let new = format!("{name}-new");
    let body = json!({"settings": {"number_of_replicas": 0}, "mappings": {"properties": {"x": {"type": "long"}}}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let before = get_index(&name).await;
    let field = json!({"properties": {"y": {"type": "keyword"}}});
    let cases = [
        (Method::PUT, format!("/{new}"), None),
        (Method::DELETE, format!("/{name}"), None),
        (Method::HEAD, format!("/{name}"), None),
        (Method::GET, format!("/{name}/_mapping"), None),
        (Method::PUT, format!("/{name}/_mapping"), Some(&field)),
        (Method::GET, "/_cat/indices".to_owned(), None),
    ];

    let mut answers = Vec::new();
    for (method, path, body) in &cases {
        let mut request =
            reqwest::Client::new().request(method.clone(), format!("{}{path}?foo=1", base_url()));
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        answers.push((status, response.text().await.unwrap()));
    }
    let new_status = reqwest::Client::new()
        .head(format!("{}/{new}", base_url()))
        .send()
        .await
        .unwrap()
        .status();
    let after = get_index(&name).await;

    delete_index_quietly(&name).await;
    delete_index_quietly(&new).await;
    for ((method, path, _), (status, text)) in cases.iter().zip(&answers) {
        assert_eq!(*status, StatusCode::BAD_REQUEST, "{method} {path}: {text}");
        if *method == Method::HEAD {
            assert!(text.is_empty(), "{method} {path}: {text}");
            continue;
        }
        let body: Value = serde_json::from_str(text).expect("JSON error body");
        assert_eq!(
            body["error"]["type"], "illegal_argument_exception",
            "{method} {path}"
        );
        assert_eq!(
            body["error"]["reason"],
            format!("request [{path}] contains unrecognized parameter: [foo]"),
            "{method} {path}"
        );
    }
    assert_eq!(
        new_status,
        StatusCode::NOT_FOUND,
        "PUT /{new}?foo=1 created it"
    );
    assert_eq!(after, before, "an index was changed");
}
