//! What the tests of the alerting plugin share.

use std::time::Duration;

use reqwest::StatusCode;
use serde_json::Value;

use crate::call::call;

/// The answer to a request that creates something. While OpenSearch makes the index that it keeps monitors in, it answers
/// others that need it with a 500.
pub async fn created(method: &str, path: &str, body: &Value) -> Value {
    let body = body.to_string();
    let mut answered = call(method, path, Some(&body)).await;
    for _ in 0..50 {
        let (status, answer) = &answered;
        if *status != StatusCode::INTERNAL_SERVER_ERROR
            || answer["error"]["reason"] != "all shards failed"
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        answered = call(method, path, Some(&body)).await;
    }
    let (status, answer) = answered;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    answer
}
