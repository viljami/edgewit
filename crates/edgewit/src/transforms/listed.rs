//! Reading transforms: the list of them, one of them, and how far they are.

use std::{cmp::Ordering, sync::Weak};

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::catalog::glob_matches;
use edgewit_transform::{Refusal, state::Checkpoints};
use serde_json::{Map, Value, json};

use super::{
    source,
    store::{self, Entry, Stored},
};
use crate::{error::OpenSearchError, params, render, state::AppState};

type Params = Query<Vec<(String, String)>>;

/// Handles `GET /_plugins/_transform`: the transforms whose ids contain `search`, sorted and in pages.
///
/// # Errors
///
/// 400 for a parameter that cannot be used.
#[utoipa::path(
    get,
    path = "/_plugins/_transform",
    params(
        ("search" = Option<String>, Query, description = "What the ids contain, with `*` wildcards."),
        ("from" = Option<i32>, Query, description = "How many to pass over."),
        ("size" = Option<i32>, Query, description = "How many to show, 20 by default."),
        ("sortField" = Option<String>, Query, description = "The field to sort by, such as `transform.updated_at`."),
        ("sortDirection" = Option<String>, Query, description = "`asc` or `desc`.")
    ),
    responses((status = 200, description = "`total_transforms` and `transforms`."))
)]
pub async fn list(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let allowed = ["search", "from", "size", "sortField", "sortDirection"];
    params::check(&uri, &query, &allowed)?;
    let pretty = render::is_pretty(&query)?;
    let wanted = Wanted::read(&query)?;
    let stored = store::read(&state.node).await?;
    let answer = wanted.of(&stored).map_err(OpenSearchError::from)?;
    Ok(render::json(&answer, pretty))
}

/// Which transforms a list shows.
struct Wanted<'a> {
    search: &'a str,
    from: usize,
    size: usize,
    /// The path of the field to sort by.
    field: &'a str,
    descending: bool,
}

impl<'a> Wanted<'a> {
    fn read(query: &'a [(String, String)]) -> Result<Self, OpenSearchError> {
        let number = |name: &str, default: i32| {
            let number = params::int(query, name)?.unwrap_or(default);
            usize::try_from(number).map_err(|_| {
                OpenSearchError::illegal_argument(format!(
                    "[{name}] parameter cannot be negative, found [{number}]"
                ))
            })
        };
        let text = |name: &str, default: &'a str| params::last(query, name).unwrap_or(default);
        let direction = text("sortDirection", "asc").to_uppercase();
        if direction != "ASC" && direction != "DESC" {
            return Err(OpenSearchError::illegal_argument(format!(
                "No enum constant org.opensearch.search.sort.SortOrder.{direction}"
            )));
        }
        Ok(Self {
            search: text("search", ""),
            from: number("from", 0)?,
            size: number("size", 20)?,
            field: text("sortField", "transform.transform_id.keyword"),
            descending: direction == "DESC",
        })
    }

    fn of(&self, stored: &Stored) -> Result<Value, Refusal> {
        let pattern = format!("*{}*", self.search.trim());
        let mut found: Vec<(&String, &Entry)> = stored
            .transforms
            .iter()
            .filter(|(id, _)| glob_matches(&pattern, id))
            .collect();
        let field = self.field.strip_suffix(".keyword").unwrap_or(self.field);
        let path = format!("/{}", field.replace('.', "/"));
        let value = |entry: &Entry| {
            json!({"transform": entry.transform})
                .pointer(&path)
                .cloned()
        };
        if let Some((_, first)) = found.first()
            && value(first).is_none()
        {
            return Err(Refusal {
                status: 400,
                kind: "query_shard_exception",
                reason: format!("No mapping found for [{}] in order to sort on", self.field),
            });
        }
        found.sort_by(|(_, one), (_, other)| {
            let order = compare(value(one).as_ref(), value(other).as_ref());
            if self.descending {
                order.reverse()
            } else {
                order
            }
        });
        let total = found.len();
        let page = found.into_iter().skip(self.from).take(self.size);
        let page: Vec<Value> = page
            .map(|(id, entry)| {
                let mut shown = entry.show(id);
                shown.as_object_mut().map(|shown| shown.remove("_version"));
                shown
            })
            .collect();
        Ok(json!({"total_transforms": total, "transforms": page}))
    }
}

/// The order of two values of a field: numbers by their value, others as text.
fn compare(one: Option<&Value>, other: Option<&Value>) -> Ordering {
    let number = |value: Option<&Value>| value.and_then(Value::as_i64);
    if let (Some(one), Some(other)) = (number(one), number(other)) {
        return one.cmp(&other);
    }
    let text = |value: Option<&Value>| match value {
        Some(Value::String(text)) => text.clone(),
        value => value.map(Value::to_string).unwrap_or_default(),
    };
    text(one).cmp(&text(other))
}

/// Handles `GET /_plugins/_transform/{id}`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_transform/{id}",
    params(("id" = String, Path, description = "The transform.")),
    responses(
        (status = 200, description = "The transform."),
        (status = 404, description = "No such transform.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let stored = store::read(&state.node).await?;
    let entry = stored.get(&id).map_err(OpenSearchError::from)?;
    Ok(render::json(&entry.show(&id), pretty))
}

/// Handles `GET /_plugins/_transform/{ids}/_explain`: how far transforms are, by their ids. `null` for one that is not
/// there.
///
/// # Errors
///
/// 400 for a parameter it does not have.
#[utoipa::path(
    get,
    path = "/_plugins/_transform/{id}/_explain",
    params(("id" = String, Path, description = "The transforms, separated by commas, with `*` wildcards.")),
    responses((status = 200, description = "`metadata_id` and `transform_metadata` of each."))
)]
pub async fn explain(
    State(state): State<AppState>,
    Path(ids): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let stored = store::read(&state.node).await?;
    let mut answer = Map::new();
    for asked in ids.split(',').filter(|id| !id.is_empty()) {
        if !asked.contains('*') {
            answer.insert(asked.to_owned(), Value::Null);
        }
    }
    for (id, entry) in &stored.transforms {
        // As in OpenSearch, a name finds every transform that contains it.
        let is_asked = |asked: &str| glob_matches(&format!("*{asked}*"), id);
        if !ids.split(',').any(is_asked) {
            continue;
        }
        let newest = newest(&state, entry).await;
        answer.insert(id.clone(), entry.state.explain(id, newest.as_ref()));
    }
    Ok(render::json(&Value::Object(answer), pretty))
}

/// How far the source of `entry` is now, when it is continuous and has run.
async fn newest(state: &AppState, entry: &Entry) -> Option<Checkpoints> {
    if entry.transform["continuous"] != true || entry.state.metadata_id.is_none() {
        return None;
    }
    let source = entry.transform["source_index"].as_str()?;
    let api = state.node.transforms.api.get().and_then(Weak::upgrade)?;
    let indices = source::indices(&state.engine, source);
    let newest = source::newest(&api, &indices).await;
    Some(newest.unwrap_or_default())
}

#[cfg(test)]
mod tests;
