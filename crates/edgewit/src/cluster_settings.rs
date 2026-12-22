//! `GET` and `PUT /_cluster/settings`: OpenSearch's cluster settings API (ADR 0019). Edgewit accepts the cluster
//! settings that tools and operators commonly set, validates their values as OpenSearch does, and keeps them:
//! persistent ones in `<data_dir>/cluster_settings.json`, transient ones until the server stops. `search.max_buckets`
//! limits the buckets an aggregation fills in, `indices.query.bool.max_clause_count` a `bool`'s clauses; the others change nothing yet, and are kept so that scripts written for
//! OpenSearch run unchanged.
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
use edgewit_cluster::state::disk::{self, Thresholds, Watermark};
use edgewit_core::{
    aggs,
    error::{ErrorKind, IndexError},
    search::limits,
};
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
    /// A disk watermark: a percentage, a ratio or a byte size (ADR 0054).
    Watermark,
}

/// The most clauses one `bool` query may have.
const MAX_CLAUSES: &str = "indices.query.bool.max_clause_count";

/// The settings Edgewit accepts, with OpenSearch 3.10.1's defaults.
const KNOWN: &[(&str, Kind, &str)] = &[
    ("action.auto_create_index", Kind::Text, "true"),
    ("action.destructive_requires_name", Kind::Bool, "false"),
    ("cluster.blocks.read_only", Kind::Bool, "false"),
    ("cluster.blocks.read_only_allow_delete", Kind::Bool, "false"),
    ("cluster.info.update.interval", Kind::Time, "30s"),
    ("cluster.max_shards_per_node", Kind::Int(1), "1000"),
    (
        "cluster.routing.allocation.disk.threshold_enabled",
        Kind::Bool,
        "true",
    ),
    (
        "cluster.routing.allocation.disk.watermark.flood_stage",
        Kind::Watermark,
        "95%",
    ),
    (
        "cluster.routing.allocation.disk.watermark.high",
        Kind::Watermark,
        "90%",
    ),
    (
        "cluster.routing.allocation.disk.watermark.low",
        Kind::Watermark,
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
    (MAX_CLAUSES, Kind::Int(1), "1024"),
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

impl Values {
    /// Refuses watermarks that do not rise from low to flood stage, as OpenSearch does, counting the defaults of the
    /// ones not set.
    fn check_watermarks(&self) -> Result<(), OpenSearchError> {
        let text = |name: &str| {
            self.get(name)
                .map_or_else(|| default_of(name).to_owned(), lookup::text)
        };
        Thresholds::check(
            &text(disk::LOW),
            &text(disk::HIGH),
            &text(disk::FLOOD_STAGE),
        )
        .map_err(OpenSearchError::illegal_argument)
    }

    /// A setting's value: the transient one over the persistent one.
    fn get(&self, name: &str) -> Option<&Value> {
        self.transient
            .get(name)
            .or_else(|| self.persistent.get(name))
    }

    /// The value of a whole-number setting, when it is set.
    fn number(&self, name: &str) -> Option<usize> {
        lookup::text(self.get(name)?).parse().ok()
    }

    /// Makes the settings that change what the node does take effect: `search.max_buckets`, the most buckets an
    /// aggregation may fill in, and [`MAX_CLAUSES`]. The others are kept only.
    fn take_effect(&self) {
        let max_buckets = self.number("search.max_buckets");
        aggs::set_max_buckets(max_buckets.unwrap_or(aggs::render::fill::MAX_BUCKETS));
        limits::set_max_clauses(self.number(MAX_CLAUSES).unwrap_or(limits::MAX_CLAUSES));
    }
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
        let values = Values {
            persistent,
            transient: Map::new(),
        };
        values.take_effect();
        Ok(Self {
            dir: Some(dir.to_owned()),
            values: Mutex::new(values),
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
        let mut values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        values.persistent = persistent;
        values.take_effect();
        Ok(())
    }

    /// The settings in effect, flat: the transient ones over the persistent ones.
    #[must_use]
    pub fn flat(&self) -> Map<String, Value> {
        let values = self.values();
        let mut flat = values.persistent;
        flat.extend(values.transient);
        flat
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
    crate::security::audit::compliance::cluster_settings_changed(
        (&persistent, &transient),
        (&values.persistent, &values.transient),
    );
    let mut next = values.clone();
    apply(&mut next.persistent, &persistent);
    apply(&mut next.transient, &transient);
    next.check_watermarks()?;
    let mut effective = next.persistent.clone();
    effective.extend(next.transient.clone());
    crate::remote::check_enabled(&effective)?;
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
    next.take_effect();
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
            if crate::remote::is_setting(&name) {
                return Ok((
                    name.clone(),
                    if value.is_null() {
                        Value::Null
                    } else {
                        crate::remote::check(&name, &value)?
                    },
                ));
            }
            let kind = KNOWN
                .iter()
                .find(|(known, ..)| *known == name)
                .map(|(_, kind, _)| *kind)
                .or_else(|| is_allocation(&name).then_some(Kind::Text));
            let Some(kind) = kind else {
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
            check(&name, kind, &text)?;
            Ok((name, Value::String(text)))
        })
        .collect()
}

/// The prefix of the cluster's allocation filters (ADR 0057): `<prefix>{require,include,exclude}.<attribute>`.
pub const FILTERS: &str = "cluster.routing.allocation.";

/// Whether `name` is a cluster allocation filter, such as `cluster.routing.allocation.exclude._name`, or an
/// awareness setting (ADR 0058).
fn is_allocation(name: &str) -> bool {
    edgewit_cluster::state::awareness::is_setting(name)
        || name
            .strip_prefix(FILTERS)
            .and_then(|rest| rest.split_once('.'))
            .is_some_and(|(group, attribute)| {
                edgewit_cluster::state::filter::GROUPS.contains(&group) && !attribute.is_empty()
            })
}

/// The default of a known setting.
fn default_of(name: &str) -> &'static str {
    KNOWN
        .iter()
        .find(|(known, ..)| *known == name)
        .map_or("", |(.., default)| default)
}

/// Refuses a value its setting does not take, with OpenSearch's wording.
fn check(name: &str, kind: Kind, text: &str) -> Result<(), OpenSearchError> {
    let refused = |reason: String| Err(OpenSearchError::illegal_argument(reason));
    match kind {
        Kind::Bool if !matches!(text, "true" | "false") => refused(format!(
            "Failed to parse value [{text}] as only [true] or [false] are allowed."
        )),
        Kind::Int(min) => match text.parse::<i64>() {
            Err(_) => refused(format!(
                "Failed to parse value [{text}] for setting [{name}]"
            )),
            Ok(number) if number < min => refused(format!(
                "Failed to parse value [{text}] for setting [{name}] must be >= {min}"
            )),
            Ok(_) => Ok(()),
        },
        // OpenSearch names the setting without `cluster.routing.` and the value in upper case.
        Kind::OneOf(words) if !words.contains(&text.to_ascii_lowercase().as_str()) => {
            refused(format!(
                "Illegal {} value [{}]",
                name.trim_start_matches("cluster.routing."),
                text.to_ascii_uppercase()
            ))
        }
        Kind::Watermark if Watermark::parse(text).is_none() => refused(format!(
            "failed to parse setting [{name}] with value [{text}] as a size in bytes: unit is missing or unrecognized"
        )),
        Kind::Time if params::duration(text).is_none() && text != "-1" => refused(format!(
            "failed to parse setting [{name}] with value [{text}] as a time value: unit is missing or unrecognized"
        )),
        _ => Ok(()),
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

mod lookup;

#[cfg(test)]
mod tests;
