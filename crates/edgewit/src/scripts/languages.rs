//! `GET /_script_language` and `GET /_script_context`: the languages Edgewit reads scripts in, what for, and what a
//! script can call there (ADR 0359).
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/get-script-language/>

use axum::{extract::Query, http::Uri, response::Response};
use edgewit_core::painless::{EXPRESSION, EXPRESSIONS, For, PAINLESS};
use serde_json::{Value, json};

use super::Params;
use crate::{params, render};

/// The languages besides painless and expression, and what their scripts are for.
const OTHERS: [(&str, &[&str]); 2] = [("knn", &["score"]), ("mustache", &["template"])];

/// A type and a name, as Java has them.
type Named = (&'static str, &'static str);

/// What scripts for a context give, and what they are called with.
type Execute = (&'static str, &'static [Named]);

const OBJECT: &str = "java.lang.Object";
const NUMBER: &str = "java.lang.Number";
const MAP: &str = "java.util.Map";
const CTX: Named = (MAP, "ctx");
const QUERY: Named = (
    "org.opensearch.index.similarity.ScriptedSimilarity$Query",
    "query",
);
const FIELD: Named = (
    "org.opensearch.index.similarity.ScriptedSimilarity$Field",
    "field",
);
const TERM: Named = (
    "org.opensearch.index.similarity.ScriptedSimilarity$Term",
    "term",
);

/// Each language with the names of its contexts, in the order of their names.
fn languages_with_contexts() -> Vec<(&'static str, Vec<&'static str>)> {
    let others = OTHERS.map(|(language, contexts)| (language, contexts.to_vec()));
    let painless = (PAINLESS, For::ALL.map(For::name).to_vec());
    let expression = (EXPRESSION, EXPRESSIONS.map(For::name).to_vec());
    let mut all: Vec<_> = [expression]
        .into_iter()
        .chain(others)
        .chain([painless])
        .collect();
    for (_, contexts) in &mut all {
        contexts.sort_unstable();
    }
    all
}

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
    let shown = languages_with_contexts().into_iter();
    let shown: Vec<Value> = shown
        .map(|(language, contexts)| json!({"language": language, "contexts": contexts}))
        .collect();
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
    let languages = languages_with_contexts().into_iter();
    let mut names: Vec<&str> = languages.flat_map(|(_, names)| names).collect();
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
    let (returns, takes) = execute(context);
    let takes: Vec<Value> = takes
        .iter()
        .map(|(kind, name)| json!({"type": kind, "name": name}))
        .collect();
    let execute = json!({"name": "execute", "return_type": returns, "params": takes});
    let getters = getters(context).iter();
    let getters =
        getters.map(|(returns, name)| json!({"name": name, "return_type": returns, "params": []}));
    std::iter::once(execute).chain(getters).collect()
}

fn execute(context: &str) -> Execute {
    match context {
        "aggregation_selector" | "filter" => ("boolean", &[]),
        "analysis" => (
            "boolean",
            &[(
                "org.opensearch.analysis.common.AnalysisPredicateScript$Token",
                "token",
            )],
        ),
        "interval" => (
            "boolean",
            &[(
                "org.opensearch.index.query.IntervalFilterScript$Interval",
                "interval",
            )],
        ),
        "trigger" => (
            "boolean",
            &[(
                "org.opensearch.alerting.script.QueryLevelTriggerExecutionContext",
                "ctx",
            )],
        ),
        "processor_conditional" => ("boolean", &[CTX]),
        "ingest" | "search" => ("void", &[CTX]),
        "aggs_init" | "aggs_map" | "derived_field" | "update" => ("void", &[]),
        "bucket_aggregation" | "terms_set" => (NUMBER, &[]),
        "number_sort" => ("double", &[]),
        "moving-function" => ("double", &[(MAP, "params"), ("double[]", "values")]),
        "script_heuristic" => ("double", &[(MAP, "params")]),
        "score" => (
            "double",
            &[(
                "org.opensearch.script.ScoreScript$ExplanationHolder",
                "explanation",
            )],
        ),
        "similarity" => (
            "double",
            &[
                ("double", "weight"),
                QUERY,
                FIELD,
                TERM,
                (
                    "org.opensearch.index.similarity.ScriptedSimilarity$Doc",
                    "doc",
                ),
            ],
        ),
        "similarity_weight" => ("double", &[QUERY, FIELD, TERM]),
        "aggs" | "aggs_combine" | "aggs_reduce" | "field" | "painless_test" => (OBJECT, &[]),
        _ => ("java.lang.String", &[]),
    }
}

/// What scripts for `context` can ask for, in the order of the names.
fn getters(context: &str) -> &'static [Named] {
    match context {
        "analysis" | "interval" | "moving-function" | "script_heuristic" | "similarity"
        | "similarity_weight" => &[],
        "field" | "filter" | "terms_set" => &[(MAP, "getDoc"), (MAP, "getParams")],
        "number_sort" | "score" | "string_sort" => {
            &[(MAP, "getDoc"), (MAP, "getParams"), ("double", "get_score")]
        }
        "aggs" => &[
            (MAP, "getDoc"),
            (MAP, "getParams"),
            (NUMBER, "get_score"),
            (OBJECT, "get_value"),
        ],
        "aggs_init" => &[(MAP, "getParams"), (OBJECT, "getState")],
        "aggs_map" => &[
            (MAP, "getDoc"),
            (MAP, "getParams"),
            (MAP, "getState"),
            ("double", "get_score"),
        ],
        "aggs_combine" => &[(MAP, "getParams"), (MAP, "getState")],
        "aggs_reduce" => &[(MAP, "getParams"), ("java.util.List", "getStates")],
        "derived_field" => &[
            (MAP, "getDoc"),
            ("java.util.List", "getEmittedValues"),
            (MAP, "getParams"),
        ],
        "update" => &[(MAP, "getCtx"), (MAP, "getParams")],
        _ => &[(MAP, "getParams")],
    }
}
