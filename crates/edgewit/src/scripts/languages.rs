//! `GET /_script_language` and `GET /_script_context`: the languages Edgewit reads scripts in, what for, and what a
//! script can call there (ADR 0359).
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/get-script-language/>

use axum::{extract::Query, http::Uri, response::Response};
use serde_json::{Value, json};

use super::Params;
use crate::{params, render};

/// Each language, and what its scripts are for.
const LANGUAGES: [(&str, &[&str]); 4] = [
    (
        "expression",
        &["aggregation_selector", "bucket_aggregation"],
    ),
    ("knn", &["score"]),
    ("mustache", &["template"]),
    (
        "painless",
        &[
            "aggregation_selector",
            "bucket_aggregation",
            "field",
            "filter",
            "ingest",
            "moving-function",
            "number_sort",
            "painless_test",
            "processor_conditional",
            "score",
            "string_sort",
            "terms_set",
            "trigger",
            "update",
        ],
    ),
];

/// Handles `GET /_script_language`.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_script_language",
    responses((status = 200, description = "`types_allowed`, and the `contexts` of each `language`.", content_type = "application/json"))
)]
pub async fn languages(uri: Uri, Query(query): Params) -> Result<Response, Response> {
    let shown = LANGUAGES
        .map(|(language, contexts)| json!({"language": language, "contexts": contexts}))
        .to_vec();
    answer(
        &uri,
        &query,
        &json!({"types_allowed": ["inline", "stored"], "language_contexts": shown}),
    )
}

/// Handles `GET /_script_context`.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_script_context",
    responses((status = 200, description = "Each context, with the `methods` of its scripts.", content_type = "application/json"))
)]
pub async fn contexts(uri: Uri, Query(query): Params) -> Result<Response, Response> {
    let mut names: Vec<&str> = LANGUAGES
        .iter()
        .flat_map(|(_, names)| names.iter().copied())
        .collect();
    names.sort_unstable();
    names.dedup();
    let shown: Vec<Value> = names
        .into_iter()
        .map(|name| json!({"name": name, "methods": methods(name)}))
        .collect();
    answer(&uri, &query, &json!({"contexts": shown}))
}

fn answer(uri: &Uri, query: &[(String, String)], body: &Value) -> Result<Response, Response> {
    params::check(uri, query, &[])?;
    Ok(render::json(body, render::is_pretty(query)?))
}

/// The Java methods of a script of `context`, by name.
fn methods(context: &str) -> Vec<Value> {
    let method = |name: &str, returns: &str, params: Value| json!({"name": name, "return_type": returns, "params": params});
    let explanation = json!([{
        "type": "org.opensearch.script.ScoreScript$ExplanationHolder",
        "name": "explanation"
    }]);
    let trigger = json!([{
        "type": "org.opensearch.alerting.script.QueryLevelTriggerExecutionContext",
        "name": "ctx"
    }]);
    let window = json!([
        {"type": "java.util.Map", "name": "params"},
        {"type": "double[]", "name": "values"}
    ]);
    let ctx = json!([{"type": "java.util.Map", "name": "ctx"}]);
    let map = |name| method(name, "java.util.Map", json!([]));
    let mut methods = vec![match context {
        "aggregation_selector" | "filter" => method("execute", "boolean", json!([])),
        "bucket_aggregation" | "terms_set" => method("execute", "java.lang.Number", json!([])),
        "moving-function" => return vec![method("execute", "double", window)],
        "number_sort" => method("execute", "double", json!([])),
        "score" => method("execute", "double", explanation),
        "trigger" => method("execute", "boolean", trigger),
        "ingest" => method("execute", "void", ctx),
        "processor_conditional" => method("execute", "boolean", ctx),
        "field" | "painless_test" => method("execute", "java.lang.Object", json!([])),
        "update" => method("execute", "void", json!([])),
        _ => method("execute", "java.lang.String", json!([])),
    }];
    let has_score = ["score", "number_sort", "string_sort"].contains(&context);
    if has_score || ["field", "filter", "terms_set"].contains(&context) {
        methods.push(map("getDoc"));
    }
    if context == "update" {
        methods.push(map("getCtx"));
    }
    methods.push(map("getParams"));
    if has_score {
        methods.push(method("get_score", "double", json!([])));
    }
    methods
}
