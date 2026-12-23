//! `GET /_cat/indices` over every index, in a container of its own so the total is known.

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::container::Container;

#[tokio::test]
async fn cat_indices_lists_every_index_and_refuses_other_formats() {
    let container = Container::start(&["-p", "127.0.0.1::9200"], &[]).await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);
    let client = reqwest::Client::new();
    for (name, body) in [
        ("a", Some(json!({"settings": {"number_of_replicas": 0}}))),
        ("b", Some(json!({"settings": {"number_of_replicas": 1}}))),
        ("c", None),
    ] {
        let mut request = client.put(format!("{base}/{name}"));
        if let Some(body) = body {
            request = request.json(&body);
        }
        assert_eq!(
            request.send().await.unwrap().status(),
            StatusCode::OK,
            "PUT /{name}"
        );
    }
    let get = |query: &'static str| {
        let url = format!("{base}/_cat/indices{query}");
        async move {
            let response = reqwest::get(url).await.unwrap();
            let status = response.status();
            (status, response.json::<Value>().await.unwrap())
        }
    };

    let (status, rows) = get("?format=json").await;
    let (yaml_status, yaml) = get("?format=yaml").await;
    let (column_status, column) = get("?h=creation.date.year").await;

    assert_eq!(status, StatusCode::OK, "{rows}");
    let mut seen: Vec<(String, String, String)> = rows
        .as_array()
        .expect("array")
        .iter()
        .map(|row| {
            let text = |key: &str| row[key].as_str().unwrap_or_default().to_owned();
            (text("index"), text("health"), text("rep"))
        })
        .collect();
    seen.sort();
    // One node cannot assign a replica, so an index that asks for one is yellow, as on OpenSearch.
    let expected: Vec<(String, String, String)> = [
        ("a", "green", "0"),
        ("b", "yellow", "1"),
        ("c", "yellow", "1"),
    ]
    .iter()
    .map(|(name, health, rep)| ((*name).to_owned(), (*health).to_owned(), (*rep).to_owned()))
    .collect();
    assert_eq!(seen, expected);
    assert_eq!(yaml_status, StatusCode::BAD_REQUEST);
    assert_eq!(yaml["error"]["type"], "illegal_argument_exception");
    assert_eq!(
        yaml["error"]["reason"],
        "Edgewit supports format [text] and [json] for _cat APIs, got [yaml]"
    );
    assert_eq!(column_status, StatusCode::BAD_REQUEST);
    assert_eq!(
        column["error"]["reason"],
        "Edgewit does not support _cat/indices column [creation.date.year]"
    );
}
