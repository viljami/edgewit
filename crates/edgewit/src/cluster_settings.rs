//! `GET` and `PUT /_cluster/settings`: OpenSearch's cluster settings API (ADR 0019). Edgewit accepts the cluster
//! settings that tools and operators commonly set, validates their values as OpenSearch does, and keeps them:
//! persistent ones in `<data_dir>/cluster_settings.json`, transient ones until the server stops, or as long as the
//! cluster does (ADR 0133). `search.max_buckets`
//! limits the buckets of a response, `indices.query.bool.max_clause_count` a `bool`'s clauses and
//! `indices.breaker.request.limit` the memory of the running searches, `search.default_search_timeout` the time of a
//! search without a `timeout`, `search.allow_expensive_queries` which queries run, `thread_pool.search.queue_size` the searches that wait, and `action.auto_create_index`
//! says which indices a write may create. The blocks and `action.destructive_requires_name` refuse requests
//! ([`crate::guards`]), `cluster.max_shards_per_node` an index too many, and the `cluster.routing.*` settings say where
//! a cluster puts its shards.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-settings/>

use std::{
    collections::BTreeMap,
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
use edgewit_cluster::state::disk::{self, Thresholds};
use edgewit_core::{
    aggs,
    catalog::glob_matches,
    error::{ErrorKind, IndexError},
    mapping::semantic::request::SETTINGS as SELECTED,
    search::{expensive, limits},
    setting::flatten,
    template::body::nest,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use self::known::{
    ADAPTIVE, DEFAULT_WEIGHT, FAIL_OPEN, IGNORE_WEIGHTS, STRICT_SEARCH, STRICT_WEIGHTS,
};
use self::known::{
    ALLOW_EXPENSIVE, DERIVED_FIELDS, Kind, MAX_CLAUSES, allocation, check, default_of, old_names,
};
use crate::{
    config::monitor,
    error::OpenSearchError,
    insights::settings as insights,
    logging::loggers,
    ml::settings::listed,
    node::Node,
    params, pressure, render,
    search::{cancel, phases, pool, timeout},
    security::switches::SENSITIVE,
    workload::busy,
};

const GET_PARAMS: &[&str] = &[
    "flat_settings",
    "include_defaults",
    "local",
    "cluster_manager_timeout",
    "master_timeout",
];
const PUT_PARAMS: &[&str] = &[
    "flat_settings",
    "cluster_manager_timeout",
    "master_timeout",
    "timeout",
];

/// The file under `data_dir` that keeps the persistent settings.
const FILE: &str = "cluster_settings.json";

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
        let text = |name: &str| self.text(name);
        Thresholds::check(
            &text(disk::LOW),
            &text(disk::HIGH),
            &text(disk::FLOOD_STAGE),
        )
        .map_err(OpenSearchError::illegal_argument)
    }

    /// A setting's value as text, or its default.
    fn text(&self, name: &str) -> String {
        self.get(name)
            .map_or_else(|| default_of(name).to_owned(), lookup::text)
    }

    /// A setting's value: the transient one over the persistent one, and those over that of its old name.
    fn get(&self, name: &str) -> Option<&Value> {
        let named = |name| {
            let transient = self.transient.get(name);
            transient.or_else(|| self.persistent.get(name))
        };
        named(name).or_else(|| named(old_names::of(name).or_else(|| allocation::wider(name))?))
    }

    /// The value of a whole-number setting, when it is set.
    fn number(&self, name: &str) -> Option<usize> {
        lookup::text(self.get(name)?).parse().ok()
    }

    /// Makes the settings that change what the node does take effect: `search.max_buckets`, the most buckets an
    /// aggregation may return, [`MAX_CLAUSES`], [`ALLOW_EXPENSIVE`], [`timeout::DEFAULT`],
    /// [`cancel::DEFAULT`], [`phases::DEFAULT`] and [`pool::QUEUE_SIZE`]. The others are read where they apply.
    fn take_effect(&self) {
        let max_buckets = self.number("search.max_buckets");
        aggs::set_max_buckets(max_buckets.unwrap_or(aggs::render::fill::MAX_BUCKETS));
        limits::set_max_clauses(self.number(MAX_CLAUSES).unwrap_or(limits::MAX_CLAUSES));
        let allowed = self.get(ALLOW_EXPENSIVE).map(lookup::text);
        expensive::set_allowed(allowed.as_deref() != Some("false"));
        let derived = self.get(DERIVED_FIELDS).map(lookup::text);
        expensive::set_derived(derived.as_deref() != Some("false"));
        timeout::set_default(self.get(timeout::DEFAULT).map(lookup::text));
        cancel::set_default(self.get(cancel::DEFAULT).map(lookup::text));
        let phases = self.get(phases::DEFAULT).map(lookup::text);
        phases::set_default(phases.as_deref() == Some("true"));
        let queue_size = self.get(pool::QUEUE_SIZE).map(lookup::text);
        pool::node().set_queue_size(queue_size.and_then(|text| text.parse().ok()));
        effect::of_limits(|name| self.text(name));
        crate::logging::follow(self.persistent.iter().chain(&self.transient));
        busy::set(
            |name| self.get(name).map(lookup::text),
            |name| self.text(name),
        );
    }
}

/// The node's cluster settings, and where the persistent ones are kept.
#[derive(Debug, Default)]
pub struct Store {
    dir: Option<PathBuf>,
    values: Mutex<Values>,
}

/// The persistent settings kept in `dir`, none when the file does not exist yet.
fn read(dir: &Path) -> io::Result<Map<String, Value>> {
    let persistent: Map<String, Value> = match edgewit_core::atomic_file::read(&dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => Map::new(),
        Err(err) => return Err(err),
    };
    Ok(persistent)
}

impl Store {
    /// The settings kept in `dir`, none when the file does not exist yet.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn load(dir: &Path) -> io::Result<Self> {
        let values = Values {
            persistent: read(dir)?,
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
        // Read without effect: the transient ones would be out of it for a moment.
        let persistent = read(dir)?;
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
        let is_secured = node.forwarder.security.get().is_some();
        let mut all: Map<String, Value> = known::all()
            .filter(|(name, ..)| {
                !values.persistent.contains_key(*name)
                    && !values.transient.contains_key(*name)
                    && (is_secured || !SENSITIVE.contains(name))
            })
            .map(|(name, kind, default)| {
                let list = matches!(
                    kind,
                    Kind::Expressions | Kind::Indices | Kind::Networks | Kind::Words
                )
                .then(|| serde_json::from_str(default).ok())
                .flatten();
                // One with a value here has it from its old name.
                let value = values.get(name).cloned().or(list);
                ((*name).to_owned(), value.unwrap_or_else(|| json!(default)))
            })
            .collect();
        all.insert(
            pressure::SETTING.to_owned(),
            node.pressure.configured().into(),
        );
        let interval = node.disk_checks.refresh_interval.clone();
        all.insert(monitor::SETTING.to_owned(), interval.into());
        let (size, queue_size) = pool::node().configured();
        all.insert(pool::SIZE.to_owned(), size.to_string().into());
        if let Some(default) = all.get_mut(pool::QUEUE_SIZE) {
            *default = queue_size.to_string().into();
        }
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
    if node.forwarder.security.get().is_none() {
        refuse_security([("persistent", &persistent), ("transient", &transient)])?;
    }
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
    order::check(|name| next.text(name))?;
    crate::workload::settings::check_order(|name| next.text(name))?;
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

/// Refuses the settings of security among `changes` on a node without it, as OpenSearch without its plugin does.
fn refuse_security(changes: [(&str, &Map<String, Value>); 2]) -> Result<(), OpenSearchError> {
    for (section, changed) in changes {
        if let Some(name) = SENSITIVE.iter().find(|name| changed.contains_key(**name)) {
            return Err(OpenSearchError::from(IndexError::of(
                ErrorKind::SettingsException,
                format!("{section} setting [{name}], not recognized"),
            )));
        }
    }
    Ok(())
}

/// The settings a body's `section` sets, flat, each value checked and as text; `null` for one to remove.
fn changes(body: &Value, section: &str) -> Result<Map<String, Value>, OpenSearchError> {
    let mut flat = Map::new();
    if let Some(settings) = body.get(section) {
        flatten("", settings, &mut flat);
    }
    flat.into_iter()
        .map(|(name, value)| {
            // `search.insights.*`: all set ones that fit, also none.
            if value.is_null() && name.ends_with('*') {
                return Ok((name, Value::Null));
            }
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
            if loggers::is_setting(&name) {
                let kept = loggers::check(section, &name, &value)?;
                return Ok((name, kept));
            }
            // Read from the configuration when the node starts.
            if [pressure::SETTING, pool::SIZE, monitor::SETTING].contains(&name.as_str()) {
                return Err(OpenSearchError::from(IndexError::of(
                    ErrorKind::SettingsException,
                    format!("{section} setting [{name}], not dynamically updateable"),
                )));
            }
            let kind = known::all()
                .find(|(known, ..)| *known == name)
                .map(|(_, kind, _)| *kind)
                .or_else(|| {
                    (is_allocation(&name) || name.starts_with(SELECTED)).then_some(Kind::Text)
                });
            let Some(kind) = kind else {
                return Err(OpenSearchError::from(IndexError::of(
                    ErrorKind::SettingsException,
                    format!("{section} setting [{name}], not recognized"),
                )));
            };
            if value.is_null() {
                return Ok((name, Value::Null));
            }
            if matches!(kind, Kind::Expressions) {
                let kept = crate::ml::settings::check(&name, &value)?;
                return Ok((name, kept));
            }
            if matches!(kind, Kind::Networks) {
                let kept = crate::ip2geo::settings::check(&name, &value)?;
                return Ok((name, kept));
            }
            if matches!(kind, Kind::Words) {
                return Ok((name, json!(listed(&value))));
            }
            if matches!(kind, Kind::Indices) {
                return Ok((name, json!(insights::read_excluded(&value)?)));
            }
            let text = lookup::text(&value);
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

/// Removes from `values` what `changes` set to `null`, by name or by a pattern, and then sets the others.
fn apply(values: &mut Map<String, Value>, changes: &Map<String, Value>) {
    let (removed, set): (Vec<_>, Vec<_>) = changes.iter().partition(|(_, value)| value.is_null());
    values.retain(|name, _| {
        let fits = |(pattern, _): &(&String, &Value)| glob_matches(pattern, name);
        !removed.iter().any(fits)
    });
    for (name, value) in set {
        values.insert(name.clone(), value.clone());
    }
}

/// Flat settings as OpenSearch renders them: as they are with `flat_settings`, else nested by their dotted names.
pub(crate) fn shape(flat: &Map<String, Value>, keep_flat: bool) -> Value {
    if keep_flat {
        return Value::Object(flat.clone());
    }
    let sorted: BTreeMap<String, Value> = flat.clone().into_iter().collect();
    nest(&sorted)
}

pub mod describe;
mod effect;
mod known;
mod lookup;
mod order;

#[cfg(test)]
mod tests;
