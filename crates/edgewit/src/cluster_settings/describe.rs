//! `GET /_cluster/settings/_describe` (ADR 0404): whether a cluster setting can change while the cluster runs, its default
//! and the values it takes.

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::error::IndexError;
use serde_json::{Map, Value, json};

use super::known::{self, Kind};
use crate::{error::OpenSearchError, node::Node, params, pressure, render, search::pool};

/// The list of attributes that copies of a shard are spread over (ADR 0058).
const AWARENESS: &str = "cluster.routing.allocation.awareness.attributes";

/// Handles `GET /_cluster/settings/_describe?settings=`: a comma list of names, and of prefixes such as `search.*`. A name
/// that is no setting is left out.
///
/// # Errors
///
/// 400 for an unrecognized parameter, without a name, and for a wildcard anywhere but after a last dot.
#[utoipa::path(
    get,
    path = "/_cluster/settings/_describe",
    params(("settings" = String, Query, description = "Names of settings, and prefixes such as `search.*`.")),
    responses((status = 200, description = "`settings`: of each one whether it is `dynamic`, its `default` and its `validation`."))
)]
pub async fn describe(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["settings"])?;
    let pretty = render::is_pretty(&query)?;
    let asked = params::last(&query, "settings").unwrap_or_default();
    let names: Vec<&str> = match asked {
        "" => Vec::new(),
        asked => asked.trim_end_matches(',').split(',').collect(),
    };
    let mistakes = mistakes(&names);
    if !mistakes.is_empty() {
        return Err(OpenSearchError::from(IndexError::validations(&mistakes)).into());
    }
    let is_asked = |setting: &str| {
        names.iter().any(|name| match name.strip_suffix('*') {
            Some(prefix) => setting.starts_with(prefix),
            None => *name == setting,
        })
    };
    let mut described = all(&node);
    described.retain(|name, _| is_asked(name));
    Ok(render::json(&json!({"settings": described}), pretty))
}

/// What OpenSearch refuses of `names`.
fn mistakes(names: &[&str]) -> Vec<String> {
    if names.is_empty() {
        return vec!["settings must contain at least one setting name or prefix".to_owned()];
    }
    // OpenSearch names the first mistake only.
    let mistake = names.iter().find_map(|name| {
        if name.trim().is_empty() {
            return Some("settings must not contain blank names".to_owned());
        }
        (name.contains('*') && !is_prefix(name)).then(|| {
            format!(
                "settings may use a single trailing wildcard such as cluster.routing.allocation.*; got [{name}]"
            )
        })
    });
    mistake.into_iter().collect()
}

/// Whether `name` is words that each end with a dot, and a `*`.
fn is_prefix(name: &str) -> bool {
    let is_word = |word: &str| {
        let mut letters = word.chars();
        !word.is_empty() && letters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    };
    name.strip_suffix(".*")
        .is_some_and(|words| words.split('.').all(is_word))
}

fn all(node: &Node) -> Map<String, Value> {
    let (size, queue_size) = pool::node().configured();
    let mut all: Map<String, Value> = known::all()
        .map(|(name, kind, default)| {
            let default = if *name == pool::QUEUE_SIZE {
                queue_size.to_string()
            } else {
                (*default).to_owned()
            };
            let described = described(true, &default, validation(*kind));
            ((*name).to_owned(), described)
        })
        .collect();
    let limit = node.pressure.configured();
    let memory = validation(Kind::Memory);
    let fixed = [
        (AWARENESS, described(true, "[]", None)),
        (pressure::SETTING, described(false, limit, memory)),
        (pool::SIZE, described(false, &size.to_string(), None)),
    ];
    all.extend(fixed.map(|(name, described)| (name.to_owned(), described)));
    all
}

fn described(dynamic: bool, default: &str, validation: Option<Value>) -> Value {
    let mut described = json!({"dynamic": dynamic, "default": default});
    if let Some(validation) = validation {
        described["validation"] = validation;
    }
    described
}

/// The type and the limits of a value, where they are all that it is checked for.
fn validation(kind: Kind) -> Option<Value> {
    Some(match kind {
        Kind::Bool | Kind::Off => json!({"type": "boolean"}),
        Kind::Int(i32::MIN) => json!({"type": "integer"}),
        Kind::Int(min) => json!({"type": "integer", "min": min.to_string()}),
        Kind::AtLeast(i64::MIN) => json!({"type": "long"}),
        Kind::AtLeast(min) => json!({"type": "long", "min": min.to_string()}),
        Kind::Between(min, max) => {
            json!({"type": "integer", "min": min.to_string(), "max": max.to_string()})
        }
        Kind::Double(min) => json!({"type": "double", "min": format!("{min:?}")}),
        Kind::Share => json!({"type": "double", "min": "0.0", "max": "1.0"}),
        Kind::Within(least, u64::MAX) => json!({"type": "time", "min": format!("{least}ms")}),
        Kind::Within(least, most) => {
            json!({"type": "time", "min": format!("{least}ms"), "max": format!("{most}ms")})
        }
        Kind::Length => json!({"type": "time", "min": "0ms"}),
        Kind::Memory => json!({"type": "memory_size", "min": "0%", "max": "100%"}),
        Kind::OneOf(_)
        | Kind::Sharing
        | Kind::Exactly(_)
        | Kind::Level
        | Kind::Time
        | Kind::Size
        | Kind::AutoCreate
        | Kind::Expressions
        | Kind::Networks
        | Kind::Expression
        | Kind::Words
        | Kind::Indices
        | Kind::Choice(_)
        | Kind::Text
        | Kind::Threshold(_)
        | Kind::Allow
        | Kind::Watermark
        | Kind::Window
        | Kind::Idle
        | Kind::AboveZero(_)
        | Kind::Mode(_)
        | Kind::WorkloadMode => return None,
    })
}

#[cfg(test)]
mod tests;
