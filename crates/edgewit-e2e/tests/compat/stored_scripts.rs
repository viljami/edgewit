//! Stored scripts, `/_scripts`, as OpenSearch 3.10.1 answers them (ADR 0220).
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>
//!
//! Ids share one namespace on the server, so each test has its own prefix, written `P` in its requests and in the
//! snapshots.

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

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

/// What Painless is for besides the aggregations over buckets.
const SCRIPTED: [&str; 23] = [
    "aggs",
    "aggs_combine",
    "aggs_init",
    "aggs_map",
    "aggs_reduce",
    "analysis",
    "field",
    "filter",
    "ingest",
    "interval",
    "moving-function",
    "number_sort",
    "painless_test",
    "processor_conditional",
    "score",
    "script_heuristic",
    "search",
    "similarity",
    "similarity_weight",
    "string_sort",
    "terms_set",
    "trigger",
    "update",
];

/// What scripts in the language `expression` are for.
const FORMULAS: [&str; 8] = [
    "aggregation_selector",
    "aggs",
    "bucket_aggregation",
    "field",
    "filter",
    "number_sort",
    "score",
    "terms_set",
];

/// Edgewit lists fewer languages and contexts than OpenSearch, but shows each as OpenSearch does.
#[tokio::test]
async fn languages_and_contexts_are_shown_as_opensearch_shows_them() {
    let (status, shown) = call("GET", "/_script_language", None).await;
    assert_eq!(status, 200);
    assert_eq!(shown["types_allowed"], json!(["inline", "stored"]));
    let contexts_of = |language: &str| {
        let all = shown["language_contexts"].as_array().unwrap();
        let found = all.iter().find(|entry| entry["language"] == language);
        found.unwrap()["contexts"].as_array().unwrap().clone()
    };
    assert_eq!(contexts_of("knn"), [json!("score")]);
    assert_eq!(contexts_of("mustache"), [json!("template")]);
    let shared = ["aggregation_selector", "bucket_aggregation"];
    for (language, contexts) in [
        ("expression", FORMULAS.as_slice()),
        ("painless", &[&shared[..], &SCRIPTED].concat()),
    ] {
        let listed = contexts_of(language);
        assert!(
            contexts
                .iter()
                .all(|context| listed.contains(&json!(context)))
        );
    }

    let (status, shown) = call("GET", "/_script_context", None).await;
    assert_eq!(status, 200);
    let named = |name: &str| {
        let all = shown["contexts"].as_array().unwrap();
        all.iter().find(|entry| entry["name"] == name).unwrap()["methods"].clone()
    };
    let scripted: Map<String, Value> = SCRIPTED
        .map(|name| (name.to_owned(), named(name)))
        .into_iter()
        .collect();
    assert_json_snapshot!("script_contexts_of_painless", scripted);
    assert_json_snapshot!(
        "script_contexts",
        json!({
            "aggregation_selector": named("aggregation_selector"),
            "bucket_aggregation": named("bucket_aggregation"),
            "moving-function": named("moving-function"),
            "score": named("score"),
            "template": named("template"),
            "trigger": named("trigger"),
        })
    );

    for path in ["/_script_language?x=1", "/_script_context?x=1"] {
        let (status, answer) = call("GET", path, None).await;
        assert_eq!(status, 400);
        let plain = path.trim_end_matches("?x=1");
        assert_eq!(
            refusal(&answer),
            format!(
                "illegal_argument_exception: request [{plain}] contains unrecognized parameter: [x]"
            )
        );
    }
}

/// The error counts what OpenSearch's class for the context is called with.
#[tokio::test]
async fn a_script_without_statements_is_refused_in_every_context() {
    let id = unique_name("empty-script");
    let mut told = Vec::new();
    for context in SCRIPTED {
        let body = r#"{"script": {"lang": "painless", "source": " "}}"#;
        let (status, answer) = call("PUT", &format!("/_scripts/{id}/{context}"), Some(body)).await;
        assert_eq!(status, 400, "{context}: {answer}");
        let mut cause = &answer["error"];
        while cause["caused_by"].is_object() {
            cause = &cause["caused_by"];
        }
        told.push(format!("{context}: {}", cause["reason"]));
    }
    insta::assert_snapshot!("scripts_without_statements", told.join("\n"));
}
