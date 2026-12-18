//! `GET` and `PUT /_cluster/settings`: OpenSearch's cluster settings API (ADR 0019). Edgewit accepts the cluster
//! settings that tools and operators commonly set, validates their values as OpenSearch does, and keeps them:
//! persistent ones in `<data_dir>/cluster_settings.json`, transient ones until the server stops. On one node they
//! change nothing yet; they are kept so that scripts written for OpenSearch run unchanged.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-settings/>

use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::error::{ErrorKind, IndexError};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{error::OpenSearchError, node::Node, params, render};

const GET_PARAMS: &[&str] = &[
    "flat_settings",
    "include_defaults",
    "local",
    "cluster_manager_timeout",
    "master_timeout",
    "timeout",
];
const PUT_PARAMS: &[&str] = &[
    "flat_settings",
    "cluster_manager_timeout",
    "master_timeout",
    "timeout",
];

/// The file under `data_dir` that keeps the persistent settings.
const FILE: &str = "cluster_settings.json";

/// How a setting's value is checked.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Bool,
    /// A whole number at least this.
    Int(i64),
    /// One of these words.
    OneOf(&'static [&'static str]),
    /// A time value such as `30s`, or `-1`.
    Time,
    /// Any text: a byte size, a percentage or a list of patterns.
    Text,
}

/// The settings Edgewit accepts, with OpenSearch 3.10.1's defaults.
const KNOWN: &[(&str, Kind, &str)] = &[
    ("action.auto_create_index", Kind::Text, "true"),
    ("action.destructive_requires_name", Kind::Bool, "false"),
    ("cluster.blocks.read_only", Kind::Bool, "false"),
    ("cluster.blocks.read_only_allow_delete", Kind::Bool, "false"),
    ("cluster.max_shards_per_node", Kind::Int(1), "1000"),
    (
        "cluster.routing.allocation.disk.threshold_enabled",
        Kind::Bool,
        "true",
    ),
    (
        "cluster.routing.allocation.disk.watermark.flood_stage",
        Kind::Text,
        "95%",
    ),
    (
        "cluster.routing.allocation.disk.watermark.high",
        Kind::Text,
        "90%",
    ),
    (
        "cluster.routing.allocation.disk.watermark.low",
        Kind::Text,
        "85%",
    ),
    (
        "cluster.routing.allocation.enable",
        Kind::OneOf(&["all", "primaries", "new_primaries", "none"]),
        "all",
    ),
    (
        "cluster.routing.rebalance.enable",
        Kind::OneOf(&["all", "primaries", "replicas", "none"]),
        "all",
    ),
    ("indices.recovery.max_bytes_per_sec", Kind::Text, "40mb"),
    ("search.default_search_timeout", Kind::Time, "-1"),
    ("search.max_buckets", Kind::Int(0), "65535"),
];

/// The persistent and transient settings, each a flat map from a setting's name to its value as text.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Values {
    persistent: Map<String, Value>,
    transient: Map<String, Value>,
}

/// The node's cluster settings, and where the persistent ones are kept.
#[derive(Debug, Default)]
pub struct Store {
    dir: Option<PathBuf>,
    values: Mutex<Values>,
}

impl Store {
    /// The settings kept in `dir`, none when the file does not exist yet.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn load(dir: &Path) -> io::Result<Self> {
        let persistent = match std::fs::read(dir.join(FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => Map::new(),
            Err(err) => return Err(err),
        };
        Ok(Self {
            dir: Some(dir.to_owned()),
            values: Mutex::new(Values {
                persistent,
                transient: Map::new(),
            }),
        })
    }

    /// Reads the persistent settings again, after the cluster manager published a new file (ADR 0022). The transient
    /// ones stay.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn reload(&self) -> io::Result<()> {
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        let persistent = Self::load(dir)?.values().persistent;
        self.values
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .persistent = persistent;
        Ok(())
    }

    fn values(&self) -> Values {
        self.values
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Handles `GET /_cluster/settings`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a non-boolean `flat_settings`, `include_defaults` or `?pretty`.
#[utoipa::path(
    get,
    path = "/_cluster/settings",
    responses((status = 200, description = "The persistent and transient cluster settings."))
)]
pub async fn get(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, GET_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let flat = params::boolean(&query, "flat_settings")?.unwrap_or(false);
    let defaults = params::boolean(&query, "include_defaults")?.unwrap_or(false);
    let values = node.settings.values();
    let mut body = json!({
        "persistent": shape(&values.persistent, flat),
        "transient": shape(&values.transient, flat),
    });
    if defaults {
        let all: Map<String, Value> = KNOWN
            .iter()
            .filter(|(name, ..)| {
                !values.persistent.contains_key(*name) && !values.transient.contains_key(*name)
            })
            .map(|(name, _, default)| ((*name).to_owned(), json!(default)))
            .collect();
        body["defaults"] = shape(&all, flat);
    }
    Ok(render::json(&body, pretty))
}

/// Handles `PUT /_cluster/settings`: sets the settings in `persistent` and `transient`, and removes those set to
/// `null`. A refused setting changes nothing.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a body that is not JSON, an unknown setting or a refused value; a 500 when
/// the persistent settings cannot be written.
#[utoipa::path(
    put,
    path = "/_cluster/settings",
    responses(
        (status = 200, description = "The settings were changed."),
        (status = 400, description = "An unknown setting or a refused value; nothing was changed."),
    )
)]
pub async fn put(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, PUT_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let flat = params::boolean(&query, "flat_settings")?.unwrap_or(false);
    let body: Value = serde_json::from_slice(&body).map_err(|err| {
        OpenSearchError::from(IndexError::of(
            ErrorKind::JsonParseException,
            format!("failed to parse the request body: {err}"),
        ))
    })?;
    let persistent = changes(&body, "persistent")?;
    let transient = changes(&body, "transient")?;
    if persistent.is_empty() && transient.is_empty() {
        return Err(OpenSearchError::from(IndexError::of(
            ErrorKind::ActionRequestValidationException,
            "Validation Failed: 1: no settings to update;",
        ))
        .into());
    }
    let store = &node.settings;
    let mut values = store.values.lock().unwrap_or_else(PoisonError::into_inner);
    let mut next = values.clone();
    apply(&mut next.persistent, &persistent);
    apply(&mut next.transient, &transient);
    if let Some(dir) = &store.dir {
        let bytes = serde_json::to_vec_pretty(&next.persistent).map_err(io::Error::other);
        bytes
            .and_then(|bytes| edgewit_core::atomic_file::write(dir, FILE, &bytes))
            .map_err(|err| {
                OpenSearchError::from(IndexError::of(
                    ErrorKind::IoException,
                    format!("cannot write the cluster settings: {err}"),
                ))
            })?;
    }
    *values = next;
    drop(values);
    let set = |changes: &Map<String, Value>| {
        let set: Map<String, Value> = changes
            .iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        shape(&set, flat)
    };
    Ok(render::json(
        &json!({
            "acknowledged": true,
            "persistent": set(&persistent),
            "transient": set(&transient),
        }),
        pretty,
    ))
}

/// The settings a body's `section` sets, flat, each value checked and as text; `null` for one to remove.
fn changes(body: &Value, section: &str) -> Result<Map<String, Value>, OpenSearchError> {
    let mut flat = Map::new();
    if let Some(settings) = body.get(section) {
        flatten("", settings, &mut flat);
    }
    flat.into_iter()
        .map(|(name, value)| {
            let Some((_, kind, _)) = KNOWN.iter().find(|(known, ..)| *known == name) else {
                return Err(OpenSearchError::from(IndexError::of(
                    ErrorKind::SettingsException,
                    format!("{section} setting [{name}], not recognized"),
                )));
            };
            if value.is_null() {
                return Ok((name, Value::Null));
            }
            let text = match value {
                Value::String(text) => text,
                other => other.to_string(),
            };
            check(&name, *kind, &text)?;
            Ok((name, Value::String(text)))
        })
        .collect()
}

/// Refuses a value its setting does not take, with OpenSearch's wording.
fn check(name: &str, kind: Kind, text: &str) -> Result<(), OpenSearchError> {
    let ok = match kind {
        Kind::Bool => matches!(text, "true" | "false"),
        Kind::Int(min) => {
            let Ok(number) = text.parse::<i64>() else {
                return Err(OpenSearchError::illegal_argument(format!(
                    "Failed to parse value [{text}] for setting [{name}]"
                )));
            };
            if number < min {
                return Err(OpenSearchError::illegal_argument(format!(
                    "Failed to parse value [{text}] for setting [{name}] must be >= {min}"
                )));
            }
            true
        }
        Kind::OneOf(words) => words.contains(&text.to_ascii_lowercase().as_str()),
        Kind::Time => params::duration(text).is_some() || text == "-1",
        Kind::Text => true,
    };
    if ok {
        Ok(())
    } else {
        Err(OpenSearchError::illegal_argument(format!(
            "illegal value [{text}] for setting [{name}]"
        )))
    }
}

/// Sets each change in `values`, removing those set to `null`.
fn apply(values: &mut Map<String, Value>, changes: &Map<String, Value>) {
    for (name, value) in changes {
        if value.is_null() {
            values.remove(name);
        } else {
            values.insert(name.clone(), value.clone());
        }
    }
}

/// Adds every leaf of `value` to `out` under its dotted name.
pub(crate) fn flatten(prefix: &str, value: &Value, out: &mut Map<String, Value>) {
    match value {
        Value::Object(map) if !map.is_empty() || prefix.is_empty() => {
            for (key, value) in map {
                let name = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&name, value, out);
            }
        }
        other => {
            out.insert(prefix.to_owned(), other.clone());
        }
    }
}

/// Flat settings as OpenSearch renders them: as they are with `flat_settings`, else nested by their dotted names.
pub(crate) fn shape(flat: &Map<String, Value>, keep_flat: bool) -> Value {
    if keep_flat {
        return Value::Object(flat.clone());
    }
    let mut nested = Map::new();
    for (name, value) in flat {
        let mut parts: Vec<&str> = name.split('.').collect();
        let leaf = parts.pop().unwrap_or_default();
        let mut map = &mut nested;
        for part in parts {
            let entry = map
                .entry(part.to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            if !entry.is_object() {
                *entry = Value::Object(Map::new());
            }
            let Value::Object(inner) = entry else {
                unreachable!("just made an object")
            };
            map = inner;
        }
        map.insert(leaf.to_owned(), value.clone());
    }
    Value::Object(nested)
}

#[cfg(test)]
mod tests;
