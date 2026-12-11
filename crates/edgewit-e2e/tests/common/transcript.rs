//! A recorded sequence of requests and responses on one index, for snapshot tests of document APIs.
//!
//! Each step keeps the request line, the status, the `Location` header and the body (JSON when it parses, else the
//! text, `null` when empty). The index name is replaced by `{index}` everywhere, so one snapshot fits every run and
//! every server.

use edgewit_e2e::base_url;
use reqwest::{Method, StatusCode, header::LOCATION};
use serde_json::{Value, json};

use crate::index::{delete_index_quietly, put_index, unique_name};

pub struct Transcript {
    index: String,
    steps: Vec<Value>,
}

impl Transcript {
    /// Creates a fresh index named after `prefix` from `create_body` and starts recording on it.
    pub async fn create(prefix: &str, create_body: &Value) -> Self {
        let index = unique_name(prefix);
        let response = put_index(&index, Some(create_body)).await;
        assert_eq!(response.status(), StatusCode::OK, "PUT /{index}");
        Self {
            index,
            steps: Vec::new(),
        }
    }

    /// Deletes the index and returns the recorded steps, in order.
    pub async fn finish(self) -> Value {
        delete_index_quietly(&self.index).await;
        Value::Array(self.steps)
    }

    /// Sends `method path` (with `{index}` replaced by the index name) and `body` byte for byte, as JSON when given.
    /// Records the step and returns the response body with the index name already redacted.
    pub async fn send(&mut self, method: &str, path: &str, body: Option<&str>) -> Value {
        let method = Method::from_bytes(method.as_bytes()).unwrap();
        let url = format!("{}{}", base_url(), path.replace("{index}", &self.index));
        let mut request = reqwest::Client::new().request(method.clone(), url);
        if let Some(body) = body {
            request = request
                .header("content-type", "application/json")
                .body(body.to_owned());
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get(LOCATION)
            .map(|value| self.redact(value.to_str().unwrap()));
        let text = response.text().await.unwrap();
        let body_value = if text.is_empty() {
            Value::Null
        } else {
            let text = self.redact(&text);
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        let request_line = match body {
            Some(body) => format!("{method} {path} {body}"),
            None => format!("{method} {path}"),
        };
        self.steps.push(json!({
            "request": request_line,
            "status": status,
            "location": location,
            "body": body_value.clone(),
        }));
        body_value
    }

    fn redact(&self, text: &str) -> String {
        text.replace(&self.index, "{index}")
    }
}
