//! Weighted routing (ADR 0211): how many searches the nodes of each value of an awareness attribute get, such as each
//! zone, none for one that is to be taken out of service. Kept in `<data_dir>/weighted_routing.json`, which the cluster
//! manager publishes.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-awareness/>

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use axum::http::Method;
use edgewit_core::{
    error::{ErrorKind, IndexError},
    java_number,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    cluster_settings::{self, DEFAULT_WEIGHT, FAIL_OPEN, IGNORE_WEIGHTS, STRICT_WEIGHTS},
    documented,
    preference::{Candidate, Pick},
    state::AppState,
};

pub mod api;
mod body;

/// The file under `data_dir` that keeps the weights.
pub const FILE: &str = "weighted_routing.json";

/// The first version whose nodes know weights.
pub const SINCE: (u64, u64) = (10, 1);

/// The version of the weights before any were set.
const NEVER_SET: i64 = -1;

/// The weights of an attribute's values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Weights {
    /// The awareness attribute.
    pub attribute: String,
    /// The weight of each of its values; none once they were deleted.
    pub values: BTreeMap<String, f64>,
    /// Grows with each change, which names the version it changes.
    pub version: i64,
}

impl Default for Weights {
    fn default() -> Self {
        Self {
            attribute: String::new(),
            values: BTreeMap::new(),
            version: NEVER_SET,
        }
    }
}

impl Weights {
    /// The weights of `attribute`: none when those of another are set.
    #[must_use]
    pub fn of(&self, attribute: &str) -> BTreeMap<String, f64> {
        if self.attribute == attribute {
            self.values.clone()
        } else {
            BTreeMap::new()
        }
    }

    /// Whether a node with `attributes` takes no searches: its weight is 0, without what follows the point.
    #[must_use]
    pub fn is_away(&self, attributes: &BTreeMap<String, String>) -> bool {
        let value = attributes.get(&self.attribute);
        let weight = value.and_then(|value| self.values.get(value));
        weight.is_some_and(|weight| weight.abs() < 1.0)
    }

    /// `metadata.weighted_shard_routing` of `_cluster/state`; none before weights were ever set.
    #[must_use]
    pub fn shown(&self) -> Option<Value> {
        let awareness = if self.values.is_empty() {
            json!({})
        } else {
            json!({&self.attribute: self.values})
        };
        let shown = json!({"awareness": awareness, "_version": self.version});
        (self.version != NEVER_SET).then_some(shown)
    }
}

/// The weights this node holds, and how often it searched a copy despite them.
#[derive(Debug, Default)]
pub struct Store {
    dir: Option<PathBuf>,
    weights: Mutex<Weights>,
    fail_open: AtomicU64,
}

fn read(dir: &Path) -> io::Result<Weights> {
    match edgewit_core::atomic_file::read(&dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Weights::default()),
        Err(err) => Err(err),
    }
}

impl Store {
    /// The weights kept in `dir`.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn load(dir: &Path) -> io::Result<Self> {
        Ok(Self {
            dir: Some(dir.to_owned()),
            weights: Mutex::new(read(dir)?),
            fail_open: AtomicU64::default(),
        })
    }

    /// Reads the file again, after the cluster manager published a new one.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn reload(&self) -> io::Result<()> {
        if let Some(dir) = &self.dir {
            *self.lock() = read(dir)?;
        }
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Weights> {
        self.weights.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn get(&self) -> Weights {
        self.lock().clone()
    }

    /// Replaces the weights by `values` of `attribute`, if `version` is the one they have.
    ///
    /// # Errors
    ///
    /// OpenSearch's 409 for another version, `check`'s refusal, or the file cannot be written.
    fn change(
        &self,
        version: i64,
        attribute: &str,
        values: BTreeMap<String, f64>,
        check: impl FnOnce(&Weights) -> Result<(), IndexError>,
    ) -> Result<(), IndexError> {
        let mut weights = self.lock();
        if weights.version != version {
            // OpenSearch's text ends with a space.
            return Err(unsupported(format!(
                "requested version is {version} but cluster weighted routing metadata is at a different version {} ",
                weights.version
            )));
        }
        check(&weights)?;
        let next = Weights {
            attribute: attribute.to_owned(),
            values,
            version: version + 1,
        };
        if let Some(dir) = &self.dir {
            let bytes = serde_json::to_vec_pretty(&next).map_err(io::Error::other);
            bytes.and_then(|bytes| edgewit_core::atomic_file::write(dir, FILE, &bytes))?;
        }
        *weights = next;
        Ok(())
    }

    /// `weighted_routing` of `_nodes/stats`.
    #[must_use]
    pub fn stats(&self) -> Value {
        json!({"stats": {"fail_open_count": self.fail_open.load(Ordering::Relaxed)}})
    }
}

/// OpenSearch's 409 for a change the weights do not allow as they are.
fn unsupported(reason: String) -> IndexError {
    IndexError::of(ErrorKind::UnsupportedWeightedRoutingStateException, reason)
}

/// How the weights in effect share the copies of a search's shards.
#[derive(Debug, Clone)]
pub struct Shares {
    store: Arc<Store>,
    weights: Weights,
    /// The weight of a node without the attribute.
    default: f64,
    /// Whether a shard is read despite the weights when no other copy is left.
    fail_open: bool,
}

impl Shares {
    /// The shares of a search that asks for `pick`; `None` while no weights are in effect.
    ///
    /// # Errors
    ///
    /// OpenSearch's 403 for a preference that names nodes, unless `cluster.routing.weighted.strict` is off.
    pub fn of(
        store: &Arc<Store>,
        settings: &cluster_settings::Store,
        pick: &Pick,
    ) -> Result<Option<Self>, IndexError> {
        let weights = store.get();
        if weights.values.is_empty() || settings.is_on(IGNORE_WEIGHTS) {
            return Ok(None);
        }
        let named = match pick {
            Pick::OnlyNodes(nodes) => !nodes.is_empty(),
            Pick::PreferNodes(_) => true,
            _ => false,
        };
        if named && settings.is_on(STRICT_WEIGHTS) {
            return Err(IndexError::of(
                ErrorKind::PreferenceBasedSearchNotAllowedException,
                "Preference type based routing not allowed with strict weighted shard routing enabled",
            ));
        }
        let default = settings.get(DEFAULT_WEIGHT);
        Ok(matches!(pick, Pick::Any | Pick::Custom(_)).then(|| Self {
            store: Arc::clone(store),
            weights,
            default: default
                .and_then(|text| java_number::parse_double(&text))
                .unwrap_or(1.0),
            fail_open: settings.is_on(FAIL_OPEN),
        }))
    }

    /// The share of a node with `attributes`; a negative weight is none.
    fn share(&self, attributes: Option<&BTreeMap<String, String>>) -> f64 {
        attributes
            .and_then(|attributes| attributes.get(&self.weights.attribute))
            .and_then(|value| self.weights.values.get(value))
            .map_or(self.default, |weight| weight.max(0.0))
    }

    /// The copy at `point`, from 0 to 1, of `copies` side by side, each as wide as its node's share. `attributes` are
    /// those of a node.
    #[must_use]
    pub fn pick<'a, 'm>(
        &self,
        copies: &[Candidate<'a>],
        attributes: impl Fn(&str) -> Option<&'m BTreeMap<String, String>>,
        point: f64,
    ) -> Option<Candidate<'a>> {
        let shares = copies.iter().map(|copy| self.share(attributes(copy.node)));
        let shares: Vec<f64> = shares.collect();
        if let Some(at) = at_point(&shares, point) {
            return Some(copies[at]);
        }
        let away = vec![1.0; copies.len()];
        let at = at_point(&away, point).filter(|_| self.fail_open)?;
        self.store.fail_open.fetch_add(1, Ordering::Relaxed);
        Some(copies[at])
    }
}

/// Which of `shares`, laid side by side, `point` of the way from the first to the last falls on. `None` when all are 0.
fn at_point(shares: &[f64], point: f64) -> Option<usize> {
    let mut left = point * shares.iter().sum::<f64>();
    let wide = shares.iter().enumerate().filter(|(_, share)| **share > 0.0);
    let mut last = None;
    for (at, share) in wide {
        last = Some(at);
        if left < *share {
            break;
        }
        left -= share;
    }
    last
}

/// The routes of the weights.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::PUT, Method::GET, Method::DELETE],
            routes!(api::put, api::get, api::delete),
        ))
        .routes(documented(&[Method::DELETE], routes!(api::delete_any)))
}

#[cfg(test)]
mod tests;
