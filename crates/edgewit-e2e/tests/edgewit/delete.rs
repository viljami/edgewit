//! `DELETE /_all` and `DELETE /*`, in a container of its own: they would delete every other test's indices on the
//! shared server, so they never run against `EDGEWIT_URL` or the oracle.

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::container::Container;

async fn send(method: reqwest::Method, url: &str) -> (StatusCode, Value) {
    let response = reqwest::Client::new()
        .request(method, url)
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn delete_all_and_star_delete_every_index() {
    let container = Container::start(&["-p", "127.0.0.1::9200"], &[]).await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);

    for (expr, names) in [("_all", &["a", "b", "c"][..]), ("*", &["a", "b"][..])] {
        for name in names {
            let (status, body) = send(reqwest::Method::PUT, &format!("{base}/{name}")).await;
            assert_eq!(status, StatusCode::OK, "PUT /{name}: {body}");
        }

        let (status, body) = send(reqwest::Method::DELETE, &format!("{base}/{expr}")).await;

        assert_eq!(status, StatusCode::OK, "DELETE /{expr}: {body}");
        assert_eq!(body, json!({"acknowledged": true}));
        for name in names {
            let (status, body) = send(reqwest::Method::GET, &format!("{base}/{name}")).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "GET /{name} after /{expr}");
            assert_eq!(body["error"]["type"], "index_not_found_exception");
        }
        let (status, listed) = send(
            reqwest::Method::GET,
            &format!("{base}/_cat/indices?format=json"),
        )
        .await;
        assert_eq!(
            (status, listed),
            (StatusCode::OK, json!([])),
            "listing after /{expr}"
        );
    }
}
