//! A recorded sequence of requests and responses on one index, for snapshot tests of document APIs.
//!
//! Each step keeps the request line, the status, the `Location` header and the body (JSON when it parses, else the
//! text, `null` when empty). The index name is replaced by `{index}` everywhere, so one snapshot fits every run and
//! every server.
//!
//! Errors keep `type`, `reason`, `root_cause` and their other fields, but not `caused_by`: OpenSearch fills it with
//! its JVM parsers' own messages, which Edgewit does not reproduce (ADR 0006). An `index_uuid` other than `_na_` is
//! random per index, so it reads `[uuid]`.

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

    /// Sends `method path` and `body` (with `{index}` replaced by the index name in both), as JSON when given.
    /// Records the step and returns the response body with the index name already redacted.
    pub async fn send(&mut self, method: &str, path: &str, body: Option<&str>) -> Value {
        let method = Method::from_bytes(method.as_bytes()).unwrap();
        let url = format!("{}{}", base_url(), path.replace("{index}", &self.index));
        let mut request = reqwest::Client::new().request(method.clone(), url);
        if let Some(body) = body {
            request = request
                .header("content-type", "application/json")
                .body(body.replace("{index}", &self.index));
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
            serde_json::from_str(&text).map_or(Value::String(text), normalize_error)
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

    /// Sends a setup request that the snapshot does not need, such as loading documents, and asserts it succeeded.
    pub async fn setup(&mut self, method: &str, path: &str, body: &str) {
        let step = self.steps.len();
        let response = self.send(method, path, Some(body)).await;
        let recorded = self.steps.remove(step);
        assert!(
            (200..300).contains(&recorded["status"].as_u64().unwrap_or(0))
                && response["errors"] != true,
            "{method} {path}: {response}"
        );
    }

    fn redact(&self, text: &str) -> String {
        text.replace(&self.index, "{index}")
    }
}

/// The body with `caused_by` removed from every error in it, `index_uuid` redacted (see the module docs), and the
/// random `node` id of each failed shard redacted.
fn normalize_error(mut body: Value) -> Value {
    normalize(&mut body);
    body
}

fn normalize(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("caused_by");
            if let Some(uuid) = object.get_mut("index_uuid")
                && uuid != "_na_"
            {
                *uuid = Value::String("[uuid]".to_owned());
            }
            if let Some(Value::Array(failures)) = object.get_mut("failed_shards") {
                for failure in failures.iter_mut().filter_map(Value::as_object_mut) {
                    if failure.contains_key("node") {
                        failure.insert("node".to_owned(), Value::String("[node]".to_owned()));
                    }
                }
            }
            object.values_mut().for_each(normalize);
        }
        Value::Array(values) => values.iter_mut().for_each(normalize),
        _ => {}
    }
}
