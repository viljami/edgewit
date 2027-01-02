//! `_reindex`, `POST /_aliases`, `PUT /{index}/_alias/{name}`, `POST /_data_stream/_modify` and `_plugins/_sql`: one request each, refused whole when any index it names is denied.

use std::collections::BTreeSet;

use axum::{
    body::Bytes,
    http::request::Parts,
    middleware::Next,
    response::{IntoResponse, Response},
};
use edgewit_core::{
    alias::{Action, put},
    data_stream::modify,
    sql::parser::Statement,
};
use edgewit_security::Subject;
use serde_json::Value;

use super::{Layer, items::refuse, missing, run};
use crate::{
    error::OpenSearchError,
    security::{audit, restrictions::refuse_write},
};

/// The action of a change of aliases.
const ALIASES: &str = "indices:admin/aliases";

/// `_reindex`: `indices:data/read/search` on `source.index`, `indices:data/write/index` on `dest.index` (and
/// `indices:admin/create` when it does not exist). With `source.remote` the source is an index of another cluster,
/// which checks its own login, so only `dest.index` counts. A body without both is refused here: the handler might
/// read it otherwise.
pub async fn reindex(
    layer: &Layer,
    subject: &Subject,
    parts: Parts,
    bytes: Bytes,
    next: Next,
) -> Response {
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let source = names(&body["source"]["index"]);
    let dest = body["dest"]["index"].as_str();
    let (Some(source), Some(dest)) = (source, dest) else {
        return OpenSearchError::illegal_argument(
            "a reindex needs source.index (a name or a list) and dest.index (a name)",
        )
        .into_response();
    };
    let mut lacking = if body["source"].get("remote").is_some() {
        Vec::new()
    } else {
        missing(layer, subject, "indices:data/read/search", &source, false)
    };
    lacking.extend(missing(
        layer,
        subject,
        "indices:data/write/index",
        dest,
        true,
    ));
    if !lacking.is_empty() {
        return refuse(subject, &lacking);
    }
    match refuse_write(layer.engine.catalog(), subject, dest, "IndexRequest") {
        Ok(()) => run(parts, bytes, next).await,
        Err(refused) => OpenSearchError::from(refused).into_response(),
    }
}

/// `_plugins/_sql`: `indices:data/read/search` on every index a `SELECT` reads, `indices:admin/mappings/get` on the
/// indices `SHOW TABLES` and `DESCRIBE` list. A body without a statement that
/// parses is passed on: the handler refuses it before reading any index.
pub async fn sql(
    layer: &Layer,
    subject: &Subject,
    parts: Parts,
    bytes: Bytes,
    next: Next,
) -> Response {
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let Some(statement) = body["query"]
        .as_str()
        .and_then(|statement| edgewit_core::sql::parser::parse(statement).ok())
    else {
        return run(parts, bytes, next).await;
    };
    let action = match &statement {
        Statement::Select(_) if statement.indices().is_empty() => {
            return run(parts, bytes, next).await;
        }
        Statement::Select(_) => "indices:data/read/search",
        Statement::ShowTables(_) | Statement::Describe { .. } => "indices:admin/mappings/get",
    };
    // Every index of a join and of its subqueries.
    let mut lacking = Vec::new();
    for index in statement.indices() {
        lacking.extend(missing(layer, subject, action, &index, false));
    }
    lacking.dedup();
    if lacking.is_empty() {
        run(parts, bytes, next).await
    } else {
        refuse(subject, &lacking)
    }
}

/// `_plugins/_ppl`: `indices:data/read/search` on every index the query and its searches in brackets read, and
/// `indices:admin/mappings/get` on the one that `describe` names. A body without a
/// query that parses is passed on, as for [`sql`].
pub async fn ppl(
    layer: &Layer,
    subject: &Subject,
    parts: Parts,
    bytes: Bytes,
    next: Next,
) -> Response {
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let Some(query) = body["query"]
        .as_str()
        .and_then(|query| edgewit_core::ppl::parser::parse(query).ok())
    else {
        return run(parts, bytes, next).await;
    };
    let mut lacking = Vec::new();
    // Who may read the metrics of a data source, its `allowedRoles` say.
    let is_index = |index: &&str| {
        !layer
            .metrics
            .as_ref()
            .is_some_and(|names| names.have(index))
    };
    if let Some(index) = query.described().filter(is_index) {
        let action = "indices:admin/mappings/get";
        lacking.extend(missing(layer, subject, action, index, false));
    }
    let action = "indices:data/read/search";
    for index in query.indices().into_iter().filter(is_index) {
        lacking.extend(missing(layer, subject, action, index, false));
    }
    lacking.dedup();
    if lacking.is_empty() {
        run(parts, bytes, next).await
    } else {
        refuse(subject, &lacking)
    }
}

/// `POST /_aliases`: `indices:admin/aliases` on every index and alias an `add` or `remove` names, `indices:admin/delete`
/// on the indices a `remove_index` names. A body whose actions do not read as the handler reads them is refused here.
pub async fn aliases(
    layer: &Layer,
    subject: &Subject,
    parts: Parts,
    bytes: Bytes,
    next: Next,
) -> Response {
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    // As the handler reads them: a list of actions, or one action alone.
    let actions = match body.get("actions") {
        Some(Value::Array(actions)) => actions.iter().collect::<Vec<_>>(),
        Some(action @ Value::Object(_)) => vec![action],
        _ => return run(parts, bytes, next).await,
    };
    let mut lacking = Vec::new();
    let mut named = Vec::new();
    for action in actions {
        let Some((kind, fields)) = action.as_object().and_then(|action| action.iter().next())
        else {
            continue;
        };
        let permission = if kind == "remove_index" {
            "indices:admin/delete"
        } else {
            ALIASES
        };
        for key in ["index", "indices", "alias", "aliases"] {
            let Some(value) = fields.get(key) else {
                continue;
            };
            let Some(expression) = names(value) else {
                return OpenSearchError::illegal_argument(format!(
                    "[{kind}] {key} must be a string or a list of strings"
                ))
                .into_response();
            };
            lacking.extend(missing(layer, subject, permission, &expression, false));
            named.push(expression);
        }
    }
    if lacking.is_empty() {
        let named: Vec<&str> = named.iter().map(String::as_str).collect();
        audit::granted(ALIASES, &named);
        run(parts, bytes, next).await
    } else {
        refuse(subject, &lacking)
    }
}

/// `PUT /{index}/_alias/{name}` and its other forms: `indices:admin/aliases` on the indices and on the alias, whether the
/// path or the body names them. What the handler cannot read, it refuses.
pub async fn alias(
    layer: &Layer,
    subject: &Subject,
    (index, name): (Option<&str>, Option<&str>),
    parts: Parts,
    bytes: Bytes,
    next: Next,
) -> Response {
    let Ok(Action::Add {
        indices, aliases, ..
    }) = put::read(index, name, &bytes)
    else {
        return run(parts, bytes, next).await;
    };
    let named = [indices.join(","), aliases.join(",")];
    let lacking: Vec<_> = named
        .iter()
        .flat_map(|names| missing(layer, subject, ALIASES, names, false))
        .collect();
    if lacking.is_empty() {
        audit::granted(ALIASES, &named.each_ref().map(String::as_str));
        run(parts, bytes, next).await
    } else {
        refuse(subject, &lacking)
    }
}

/// `POST /_data_stream/_modify`: `indices:admin/data_stream/modify` on every stream and index that an action names. What
/// the handler cannot read, it refuses.
pub async fn data_streams(
    layer: &Layer,
    subject: &Subject,
    parts: Parts,
    bytes: Bytes,
    next: Next,
) -> Response {
    const MODIFY: &str = "indices:admin/data_stream/modify";
    let Ok(changes) = modify::parse(&bytes) else {
        return run(parts, bytes, next).await;
    };
    let named: BTreeSet<&str> = changes
        .iter()
        .flat_map(|change| [change.stream.as_str(), change.index.as_str()])
        .collect();
    let lacking: Vec<_> = named
        .iter()
        .flat_map(|name| missing(layer, subject, MODIFY, name, true))
        .collect();
    if lacking.is_empty() {
        audit::granted(MODIFY, &Vec::from_iter(named));
        run(parts, bytes, next).await
    } else {
        refuse(subject, &lacking)
    }
}

/// A name or a list of names, as a comma expression.
fn names(value: &Value) -> Option<String> {
    match value {
        Value::String(name) => Some(name.clone()),
        Value::Array(list) => list
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .map(|names| names.join(",")),
        _ => None,
    }
}
