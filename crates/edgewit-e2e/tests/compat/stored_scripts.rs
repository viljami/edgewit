//! Stored scripts, `/_scripts`, as OpenSearch 3.10.1 answers them (ADR 0220).
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>
//!
//! Ids share one namespace on the server, so each test has its own prefix, written `P` in its requests and in the
//! snapshots.

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{call::call, index::unique_name, shapes::refusal};

/// The answers to `requests`, one after the other: an error in a line, or the status and the body.
pub async fn answers(prefix: &str, requests: &[(&str, &str, Option<Value>)]) -> Vec<Value> {
    let mut shown = Vec::new();
    for (method, path, body) in requests {
        let sent = body
            .as_ref()
            .map(|body| body.to_string().replace("P-", &format!("{prefix}-")));
        let path = path.replace("P-", &format!("{prefix}-"));
        let (status, answer) = call(method, &path, sent.as_deref()).await;
        let answer = if answer["error"].is_null() {
            json!([status.as_u16(), answer])
        } else {
            json!(format!("{status} {}", refusal(&answer)))
        };
        let request = json!([format!("{method} {path}"), body, answer]).to_string();
        shown.push(serde_json::from_str(&request.replace(prefix, "P")).unwrap());
    }
    shown
}

fn mustache(source: &Value) -> Value {
    json!({"script": {"lang": "mustache", "source": source}})
}

#[tokio::test]
async fn a_script_is_kept_shown_and_deleted() {
    let prefix = unique_name("script");
    let search = json!({"query": {"term": {"k": "{{k}}"}}, "size": "{{n}}", "sort": ["n"], "min_score": 1.5});
    let plain = json!({"script": {"lang": "mustache", "code": "a {{b}}", "options": {"content_type": "text/plain"}, "other": 1}});
    let shown = answers(
        &prefix,
        &[
            ("GET", "/_scripts/P-a", None),
            ("PUT", "/_scripts/P-a", Some(mustache(&search))),
            ("GET", "/_scripts/P-a", None),
            ("POST", "/_scripts/P-a", Some(mustache(&json!("{{a}}")))),
            ("GET", "/_scripts/P-a?cluster_manager_timeout=30s", None),
            ("PUT", "/_scripts/P-b/template?timeout=30s", Some(plain)),
            ("POST", "/_scripts/P-c/template", Some(json!({}))),
            (
                "GET",
                "/_cluster/state/metadata?filter_path=metadata.stored_scripts.P-*",
                None,
            ),
            ("GET", "/_scripts/P-a,P-b", None),
            ("GET", "/_scripts/P-*", None),
            ("DELETE", "/_scripts/P-*", None),
            ("DELETE", "/_scripts/P-a", None),
            ("DELETE", "/_scripts/P-b", None),
            ("DELETE", "/_scripts/P-c", None),
            ("DELETE", "/_scripts/P-a", None),
            ("GET", "/_scripts/P-a", None),
        ],
    )
    .await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn scripts_that_are_refused() {
    let prefix = unique_name("script");
    let script = |script: Value| Some(json!({"script": script}));
    let with =
        |options: Value| script(json!({"lang": "mustache", "source": "x", "options": options}));
    let shown = answers(
        &prefix,
        &[
            ("PUT", "/_scripts/P-a", None),
            ("PUT", "/_scripts/P-a", Some(json!([1]))),
            ("PUT", "/_scripts/P-a", Some(json!({"source": "x"}))),
            ("PUT", "/_scripts/P-a", script(json!("x"))),
            ("PUT", "/_scripts/P-a", script(json!({"source": "x"}))),
            (
                "PUT",
                "/_scripts/P-a",
                script(json!({"lang": "", "source": "x"})),
            ),
            (
                "PUT",
                "/_scripts/P-a",
                script(json!({"lang": "zz", "source": "x"})),
            ),
            (
                "PUT",
                "/_scripts/P-a",
                script(json!({"lang": 3, "source": "x"})),
            ),
            (
                "PUT",
                "/_scripts/P-a",
                script(json!({"lang": "mustache", "source": 5})),
            ),
            (
                "PUT",
                "/_scripts/P-a",
                script(json!({"lang": "mustache", "code": [1]})),
            ),
            ("PUT", "/_scripts/P-a", script(json!({"lang": "painless"}))),
            ("PUT", "/_scripts/P-a", with(json!({"a": "b"}))),
            ("PUT", "/_scripts/P-a", with(json!(3))),
            ("PUT", "/_scripts/P-%23", with(json!({}))),
            ("PUT", "/_scripts/P-a/nope", with(json!({}))),
            ("PUT", "/_scripts/P-a/score", with(json!({}))),
            ("PUT", "/_scripts/P-a?context=nope", with(json!({}))),
            (
                "PUT",
                "/_scripts/P-a/template?context=score",
                Some(mustache(&json!("{{#a}}"))),
            ),
            ("PUT", "/_scripts/P-a?timeout=1x", with(json!({}))),
            ("PUT", "/_scripts/P-a?foo=1", with(json!({}))),
            ("GET", "/_scripts/P-a?local=true", None),
            ("GET", "/_scripts/P-a", None),
        ],
    )
    .await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn a_script_has_a_longest_size() {
    let id = unique_name("script");
    let put = async |bytes: usize| {
        let body = mustache(&json!("x".repeat(bytes - 42))).to_string();
        assert_eq!(body.len(), bytes);
        let (status, answer) = call("PUT", &format!("/_scripts/{id}"), Some(&body)).await;
        let reason = answer["error"]["reason"].as_str().unwrap_or_default();
        (status.as_u16(), reason.to_owned())
    };
    assert_eq!(put(65_535).await, (200, String::new()));
    let reason = format!(
        "exceeded max allowed stored script size in bytes [65535] with size [65536] for script [{id}]"
    );
    assert_eq!(put(65_536).await, (400, reason));
    let _ = call("DELETE", &format!("/_scripts/{id}"), None).await;
}
