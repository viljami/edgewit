//! What the cluster settings say of every index (ADR 0444): how many replicas an index gets that does not say it
//! (`cluster.default_number_of_replicas`), how often one refreshes that does not say it
//! (`cluster.default.index.refresh_interval`), and the shortest time between refreshes that a request may ask for
//! (`cluster.minimum.index.refresh_interval`). Also the copies an index must have a multiple of
//! (`cluster.routing.allocation.awareness.balance`) and how long the replicas of a node that left wait for it
//! (`cluster.routing.allocation.unassigned.node_left.delayed_timeout`, ADR 0458).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use std::{
    borrow::Cow,
    sync::{PoisonError, RwLock},
    time::Duration,
};

use serde_json::{Map, Value, json};

use super::{AUTO_EXPAND_REPLICAS, REFRESH_INTERVAL, REPLICAS, flat, time::refresh_interval};
use crate::{error::IndexError, units};

pub(crate) mod copies;

/// The cluster settings for all indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Defaults {
    /// The replicas of a new index. OpenSearch takes a negative number here and refuses it when an index is created.
    pub replicas: i32,
    /// The time between refreshes; none for never.
    pub refresh_every: Option<Duration>,
    /// The shortest time between refreshes a request may ask for.
    pub shortest_refresh: Duration,
    /// How many copies an index must have a multiple of ([`copies`]); 1 for any number.
    pub attributes: u32,
    /// How long the replicas of a node that left wait for it, unless their index says it.
    pub delayed: Duration,
}

impl Default for Defaults {
    fn default() -> Self {
        OPENSEARCH
    }
}

/// OpenSearch's defaults.
const OPENSEARCH: Defaults = Defaults {
    replicas: 1,
    refresh_every: Some(Duration::from_secs(1)),
    shortest_refresh: Duration::ZERO,
    attributes: 1,
    delayed: Duration::from_secs(60),
};

/// Those of this node, as `PUT _cluster/settings` last set them.
static NODE: RwLock<Defaults> = RwLock::new(OPENSEARCH);

/// Sets this node's.
pub fn set(defaults: Defaults) {
    *NODE.write().unwrap_or_else(PoisonError::into_inner) = defaults;
}

/// This node's.
#[must_use]
pub fn get() -> Defaults {
    *NODE.read().unwrap_or_else(PoisonError::into_inner)
}

impl Defaults {
    /// The replicas of a new index that was created with `settings`, when they leave the number to the cluster and
    /// that is not the one an index has anyway.
    pub(crate) fn replicas_beside(self, settings: &Value) -> Option<String> {
        let says = |(key, value): &(String, Option<String>)| {
            key == REPLICAS || (key == AUTO_EXPAND_REPLICAS && value.as_deref() != Some("false"))
        };
        let differs = self.replicas != OPENSEARCH.replicas;
        (differs && !flat(settings).iter().any(says)).then(|| self.replicas.to_string())
    }

    /// Refuses `settings` that ask for refreshes more often than the cluster allows.
    pub(crate) fn check_refresh(
        self,
        settings: &[(String, Option<String>)],
    ) -> Result<(), IndexError> {
        let asked = settings
            .iter()
            .find(|(key, _)| key == REFRESH_INTERVAL)
            .and_then(|(_, value)| value.as_deref());
        // A value that cannot be read has its own error.
        let asked = asked.and_then(|text| refresh_interval(REFRESH_INTERVAL, text).ok().flatten());
        let Some(asked) = asked.filter(|asked| *asked < self.shortest_refresh) else {
            return Ok(());
        };
        Err(IndexError::illegal_argument(format!(
            "invalid {REFRESH_INTERVAL} [{}]: cannot be smaller than cluster.minimum.index.refresh_interval [{}]",
            shown(asked),
            shown(self.shortest_refresh)
        )))
    }
}

/// `body`, which creates an index, with the replicas of the cluster in it when it leaves them out.
pub(crate) fn with_replicas(body: &[u8]) -> Cow<'_, [u8]> {
    let defaults = get();
    if defaults.replicas == OPENSEARCH.replicas {
        return Cow::Borrowed(body);
    }
    let mut parsed = match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(parsed)) => parsed,
        _ if body.iter().all(u8::is_ascii_whitespace) => Map::new(),
        // The body has its own error.
        _ => return Cow::Borrowed(body),
    };
    let settings = parsed.entry("settings").or_insert_with(|| json!({}));
    let replicas = defaults.replicas_beside(settings);
    let (Some(replicas), Value::Object(settings)) = (replicas, settings) else {
        return Cow::Borrowed(body);
    };
    settings.insert(REPLICAS.to_owned(), replicas.into());
    Cow::Owned(Value::Object(parsed).to_string().into_bytes())
}

/// Refuses the `settings` of an index template that ask for refreshes more often than the cluster allows.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check_refresh_in(settings: &Value) -> Result<(), IndexError> {
    get().check_refresh(&flat(settings))
}

/// Refuses the settings of a create `body` as [`check_refresh_in`] does. A body that cannot be read is refused later.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check_refresh_of(body: &[u8]) -> Result<(), IndexError> {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    body.get("settings").map_or(Ok(()), check_refresh_in)
}

/// `time` as OpenSearch writes it.
fn shown(time: Duration) -> String {
    if time.is_zero() {
        return "0s".to_owned();
    }
    units::time_text(i64::try_from(time.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests;
