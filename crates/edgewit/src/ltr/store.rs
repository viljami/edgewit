//! The stores, each of which is an index of its own.

use axum::{
    http::{Method, StatusCode},
    response::IntoResponse,
};
use edgewit_core::search::ltr::stored::{DEFAULT_STORE, index};
use serde_json::{Map, Value, json};

use super::{Answer, Ask, refuse};
use crate::{error::OpenSearchError, internal, render, sm_jobs::encode};

/// Says which release of the plugin's index format a store has, and so that an index is a store.
const VERSION: &str = "index.ltrstore_version";

/// The longest name that the first letters are looked up of.
const LONGEST: u32 = 512;

/// How many types of elements are counted at most.
const TYPES: u32 = 100;

/// The names that would be mistaken for a part of the path.
const TAKEN: [&str; 10] = [
    "feature",
    "features",
    "feature*",
    "features*",
    "feature_set",
    "feature_sets",
    "feature_Set",
    "feature_Sets",
    "model",
    "models",
];

/// Checks that the name of the store is one that an index can have. The node reads its index with all permissions, so the
/// name must not reach another one.
pub(super) fn check(ask: &Ask) -> Result<(), axum::response::Response> {
    let Some(name) = &ask.store else {
        return Ok(());
    };
    let is_writing = matches!(ask.method, Method::PUT | Method::POST);
    if is_writing && TAKEN.contains(&name.as_str()) {
        return Err(refuse(
            "A featurestore name cannot be based on the words [feature], [featureset] and [model]",
        ));
    }
    let wrong = [' ', '"', '*', '\\', '<', '|', ',', '>', '/', '?', '#', ':'];
    if name.contains(wrong) {
        return Err(refuse(format!(
            "Invalid feature store name [{name}]: must not contain the following characters [ , \", *, \\, <, |, ,, >, /, ?]"
        )));
    }
    Ok(())
}

impl Ask {
    /// The index of the store.
    pub(super) fn index(&self) -> String {
        index(self.store.as_deref())
    }

    /// The path of the store's index.
    pub(super) fn path(&self) -> String {
        format!("/{}", encode(&self.index()))
    }

    pub(super) fn has_store(&self) -> bool {
        self.state.engine.catalog().get(&self.index()).is_some()
    }

    /// Refuses the request when the store is not there.
    pub(super) fn needs_store(&self) -> Result<(), OpenSearchError> {
        if self.has_store() {
            return Ok(());
        }
        Err(OpenSearchError::illegal_argument(format!(
            "Store [{}] does not exist, please create it first.",
            self.index()
        )))
    }
}

/// Handles `PUT /_ltr` and `PUT /_ltr/{store}`: makes a store.
///
/// # Errors
///
/// 400 when it is there already, or for a name that cannot be used.
#[utoipa::path(
    put,
    path = "/_ltr/{store}",
    params(("store" = String, Path, description = "The store. `PUT /_ltr` makes the default one.")),
    responses(
        (status = 200, description = "The store is there."),
        (status = 400, description = "It was there before, or its name cannot be used.")
    )
)]
pub async fn create(ask: &Ask) -> Answer {
    let pretty = ask.checked(&[])?;
    let api = ask.state.node.api.get().map_err(OpenSearchError::from)?;
    let replicas = internal::replicas(api.clone()).await;
    let analyzer =
        |filter: &str| json!({"type": "custom", "tokenizer": "keyword", "filter": [filter]});
    let kept = json!({"type": "object", "enabled": false});
    let body = json!({
        "settings": {
            "index.hidden": true,
            "index.priority": i32::MAX,
            VERSION: 2,
            "number_of_shards": 1,
            "number_of_replicas": replicas,
            "analysis": {
                "filter": {
                    "ltr_edge_ngram": {"type": "edge_ngram", "min_gram": 1, "max_gram": LONGEST},
                    "ltr_length": {"type": "length", "max": LONGEST},
                },
                "analyzer": {
                    "name_prefix": analyzer("ltr_edge_ngram"),
                    "name_prefix_search": analyzer("ltr_length"),
                },
            },
        },
        "mappings": {
            "dynamic": "strict",
            "properties": {
                "name": {
                    "type": "text",
                    "analyzer": "keyword",
                    "fields": {"prefix": {
                        "type": "text", "analyzer": "name_prefix", "search_analyzer": "name_prefix_search",
                    }},
                },
                "type": {"type": "keyword"},
                "feature": kept,
                "featureset": kept,
                "model": kept,
            },
        },
    });
    let answered = internal::answer(api, Method::PUT, &ask.path(), Some(&body)).await;
    let (status, value) = answered.map_err(OpenSearchError::from)?;
    Ok((status, render::json(&value, pretty)).into_response())
}

/// Handles `DELETE /_ltr` and `DELETE /_ltr/{store}`: deletes a store with all that is in it.
///
/// # Errors
///
/// 404 when it is not there.
#[utoipa::path(
    delete,
    path = "/_ltr/{store}",
    params(("store" = String, Path, description = "The store. `DELETE /_ltr` deletes the default one.")),
    responses(
        (status = 200, description = "The store is gone."),
        (status = 404, description = "There is no such store.")
    )
)]
pub async fn delete(ask: &Ask) -> Answer {
    let pretty = ask.checked(&[])?;
    ask.pass(Method::DELETE, &ask.path(), pretty).await
}

/// Handles `GET /_ltr/{store}`: whether a store is there.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_ltr/{store}",
    params(("store" = String, Path, description = "The store.")),
    responses(
        (status = 200, description = "It is there."),
        (status = 404, description = "It is not there.")
    )
)]
pub fn exists(ask: &Ask) -> Answer {
    let pretty = ask.checked(&[])?;
    let exists = ask.has_store();
    let status = if exists {
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    };
    Ok((status, render::json(&json!({"exists": exists}), pretty)).into_response())
}

/// Handles `GET /_ltr`: the stores, and how many elements of each type they have.
///
/// # Errors
///
/// 400 for an unknown parameter, 503 when the node is not ready.
#[utoipa::path(
    get,
    path = "/_ltr",
    responses((status = 200, description = "The stores by their names."))
)]
pub async fn list(ask: &Ask) -> Answer {
    let pretty = ask.checked(&[])?;
    let mut stores = Map::new();
    for (index, version) in all(ask) {
        let name = index
            .strip_prefix(DEFAULT_STORE)
            .and_then(|rest| rest.strip_prefix('_'));
        let name = name.unwrap_or("_default_").to_owned();
        let Some(counts) = unless_gone(counts(ask, &index).await)? else {
            continue;
        };
        let store = json!({"store": name, "index": index, "version": version, "counts": counts});
        stores.insert(name, store);
    }
    Ok(render::json(&json!({"stores": stores}), pretty))
}

/// The indices of all stores, with their versions.
pub(super) fn all(ask: &Ask) -> Vec<(String, u64)> {
    let catalog = ask.state.engine.catalog();
    let names = catalog.resolve(&format!("{DEFAULT_STORE}*"));
    let names = names.unwrap_or_default().into_iter();
    let stores = names.filter_map(|name| {
        let rest = name.strip_prefix(DEFAULT_STORE)?;
        let version = catalog.get(&name)?.settings.ltr_store()?;
        (rest.is_empty() || rest.starts_with('_')).then_some((name, version))
    });
    stores.collect()
}

/// What was `read` of a store, or `None` when somebody deleted the store meanwhile.
pub(super) fn unless_gone<T>(
    read: Result<T, OpenSearchError>,
) -> Result<Option<T>, OpenSearchError> {
    match read {
        Ok(read) => Ok(Some(read)),
        Err(error) if error.status() == StatusCode::NOT_FOUND => Ok(None),
        Err(error) => Err(error),
    }
}

/// How many elements of each type the store in `index` has.
pub(super) async fn counts(ask: &Ask, index: &str) -> Result<Map<String, Value>, OpenSearchError> {
    let body = json!({"size": 0, "aggs": {"type": {"terms": {"field": "type", "size": TYPES}}}});
    let path = format!("/{}/_search", encode(index));
    let api = ask.state.node.api.get()?;
    let answer = internal::send(api, Method::POST, &path, Some(&body)).await?;
    let buckets = answer["aggregations"]["type"]["buckets"].as_array();
    let counts = buckets.into_iter().flatten().filter_map(|bucket| {
        Some((
            bucket["key"].as_str()?.to_owned(),
            bucket["doc_count"].clone(),
        ))
    });
    Ok(counts.collect())
}
