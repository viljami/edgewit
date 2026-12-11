//! Index names in the path are percent-decoded on every index route, as OpenSearch does (#108). A non-ASCII name
//! can only be sent encoded, so without this an index could be created but never read.

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::index::{delete_index_quietly, unique_name};
use edgewit_e2e::base_url;

async fn send(method: Method, path: &str, body: Option<&Value>) -> (StatusCode, Value) {
    let mut request = reqwest::Client::new().request(method, format!("{}{path}", base_url()));
    if let Some(body) = body {
        request = request.json(body);
    }
    let response = request.send().await.unwrap();
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn encoded_index_names_are_decoded_on_every_route() {
    let prefix = unique_name("encoded");
    let name = format!("{prefix}-éé");
    let encoded = format!("/{prefix}-%C3%A9%C3%A9");
    let settings = json!({"settings": {"number_of_replicas": 0}});
    let field = json!({"properties": {"f": {"type": "keyword"}}});

    let created = send(Method::PUT, &encoded, Some(&settings)).await;
    let got = send(Method::GET, &encoded, None).await;
    let head = send(Method::HEAD, &encoded, None).await;
    let put_mapping = send(Method::PUT, &format!("{encoded}/_mapping"), Some(&field)).await;
    let mapping = send(Method::GET, &format!("{encoded}/_mapping"), None).await;
    let deleted = send(Method::DELETE, &encoded, None).await;

    delete_index_quietly(&encoded[1..]).await;
    assert_eq!(created.0, StatusCode::OK, "{}", created.1);
    assert_eq!(created.1["index"], name.as_str());
    assert_eq!(got.0, StatusCode::OK, "{}", got.1);
    assert!(got.1.get(&name).is_some(), "{}", got.1);
    assert_eq!(head.0, StatusCode::OK);
    assert_eq!(put_mapping.0, StatusCode::OK, "{}", put_mapping.1);
    assert_eq!(
        mapping.1[&name]["mappings"]["properties"]["f"]["type"], "keyword",
        "{}",
        mapping.1
    );
    assert_eq!(deleted, (StatusCode::OK, json!({"acknowledged": true})));
}

#[tokio::test]
async fn encoded_ascii_characters_name_the_same_index() {
    let prefix = unique_name("encoded-ascii");
    let names = [format!("{prefix}-a.b"), format!("{prefix}-a+b")];
    let settings = json!({"settings": {"number_of_replicas": 0}});
    for name in &names {
        let (status, body) = send(Method::PUT, &format!("/{name}"), Some(&settings)).await;
        assert_eq!(status, StatusCode::OK, "PUT /{name}: {body}");
    }

    let dot = send(Method::GET, &format!("/{prefix}-a%2Eb"), None).await;
    let plus = send(Method::HEAD, &format!("/{prefix}-a%2Bb"), None).await;

    for name in &names {
        delete_index_quietly(name).await;
    }
    assert_eq!(dot.0, StatusCode::OK, "{}", dot.1);
    assert!(dot.1.get(&names[0]).is_some(), "{}", dot.1);
    assert_eq!(plus.0, StatusCode::OK);
}
