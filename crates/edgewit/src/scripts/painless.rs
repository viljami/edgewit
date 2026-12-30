//! `_scripts/painless/_execute` and `_scripts/painless/_context` (ADR 0486): runs a script on its own, and lists what
//! scripts may use.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/exec-script/>

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    painless::{self, For, Member, Shown, Trial},
};
use serde_json::{Value, json};
use std::sync::Arc;

use super::Params;
use crate::{error::OpenSearchError, params, render, search};

/// Handles `GET /_scripts/painless/_execute`.
///
/// # Errors
///
/// 400 for a body that OpenSearch refuses and for a script that fails.
#[utoipa::path(
    get,
    path = "/_scripts/painless/_execute",
    responses((status = 200, description = "`result`: what the script gives, as a text.", content_type = "application/json"))
)]
pub async fn execute(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let run = move || match painless::trial(&String::from_utf8_lossy(&body))? {
        Trial::Alone(script) => painless::alone(&script).map(Value::from),
        Trial::On {
            index,
            script,
            sample,
        } => {
            let name = engine.catalog().single_index(&index)?;
            let meta = engine
                .catalog()
                .get(&name)
                .ok_or_else(|| IndexError::not_found(&name))?;
            painless::on_sample(&meta, &script, &sample)
        }
    };
    let result = search::searching(run).await?;
    Ok(render::json(&json!({"result": result}), pretty))
}

/// Handles `POST /_scripts/painless/_execute`, the same as `GET`.
///
/// # Errors
///
/// As `GET /_scripts/painless/_execute`.
#[utoipa::path(
    post,
    path = "/_scripts/painless/_execute",
    responses((status = 200, description = "`result`: what the script gives, as a text.", content_type = "application/json"))
)]
pub async fn post_execute(
    engine: State<Arc<Engine>>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    execute(engine, uri, query, body).await
}

/// Handles `GET /_scripts/painless/_context`: the contexts that scripts run in, or with `context` what one of them may use.
///
/// # Errors
///
/// 400 for a context that Edgewit runs no scripts in.
#[utoipa::path(
    get,
    path = "/_scripts/painless/_context",
    responses((status = 200, description = "`contexts`, or the `classes` of one.", content_type = "application/json"))
)]
pub async fn context(uri: Uri, Query(query): Params) -> Result<Response, Response> {
    params::check(&uri, &query, &["context"])?;
    let pretty = render::is_pretty(&query)?;
    let Some(name) = params::last(&query, "context") else {
        let contexts = For::ALL.map(For::name);
        return Ok(render::json(&json!({"contexts": contexts}), pretty));
    };
    let Some(context) = For::named(name) else {
        let why = format!("script context [{name}] not found");
        return Err(OpenSearchError::from(IndexError::illegal_argument(why)).into());
    };
    let classes: Vec<Value> = painless::classes(context.library())
        .iter()
        .map(class)
        .collect();
    let functions = painless::functions(context.library());
    let (bound, imported): (Vec<_>, Vec<_>) =
        { functions.iter() }.partition(|function| function.kept.is_some());
    let bound = bound.into_iter().map(|function| {
        let mut shown = method(&function.member);
        shown["read_only"] = json!(function.kept);
        shown
    });
    let imported = imported
        .into_iter()
        .map(|function| method(&function.member));
    let shown = json!({
        "name": name,
        "classes": classes,
        "imported_methods": imported.collect::<Vec<Value>>(),
        "class_bindings": bound.collect::<Vec<Value>>(),
        "instance_bindings": [],
    });
    Ok(render::json(&shown, pretty))
}

fn method(member: &Member) -> Value {
    json!({
        "declaring": member.of,
        "name": member.name,
        "return": member.gives,
        "parameters": member.takes,
    })
}

fn class(class: &Shown) -> Value {
    let make = |member: &Member| json!({"declaring": member.of, "parameters": member.takes});
    let constant = |member: &Member| json!({"declaring": member.of, "name": member.name, "type": member.gives});
    let all = |members: &[Member], show: &dyn Fn(&Member) -> Value| -> Vec<Value> {
        members.iter().map(show).collect()
    };
    json!({
        "name": class.name,
        "imported": true,
        "constructors": all(&class.makes, &make),
        "static_methods": all(&class.statics, &method),
        "methods": all(&class.members, &method),
        "static_fields": all(&class.constants, &constant),
        "fields": [],
    })
}
