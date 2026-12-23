//! The create body's `settings` (spec §4, ADR 0005, T-52).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>

use std::{fmt::Display, str::FromStr, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    error::IndexError,
    mapping::{FieldType, Mappings},
};
use time::{positive_time, refresh_interval, time_value};

const SHARDS: &str = "index.number_of_shards";
const REPLICAS: &str = "index.number_of_replicas";
const REFRESH_INTERVAL: &str = "index.refresh_interval";
const AUTO_EXPAND_REPLICAS: &str = "index.auto_expand_replicas";
const DEFAULT_PIPELINE: &str = "index.default_pipeline";
const FINAL_PIPELINE: &str = "index.final_pipeline";
/// How long a cluster waits for a node that left before it copies the node's replicas elsewhere (ADR 0051).
const DELAYED_TIMEOUT: &str = "index.unassigned.node_left.delayed_timeout";
/// OpenSearch's default for [`DELAYED_TIMEOUT`].
const DEFAULT_DELAYED_TIMEOUT: Duration = Duration::from_secs(60);
/// The block the disk monitor sets on an index with a copy on a disk past the flood stage watermark (ADR 0056):
/// documents may be deleted, not written.
pub const READ_ONLY_ALLOW_DELETE: &str = "index.blocks.read_only_allow_delete";
/// A follower index's leader (ADR 0087): set by cross-cluster replication only, never by a client.
pub const FOLLOWER_OF: &str = "index.plugins.replication.follower.leader_index";
/// The prefix of the index's allocation filters (ADR 0057): `<prefix>{require,include,exclude}.<attribute>`.
pub const ROUTING_ALLOCATION: &str = "index.routing.allocation.";
/// Amazon OpenSearch Serverless's retention and timestamp settings (ADR 0012).
const RETENTION: &str = "index.data.retention";
const TIMESTAMP_FIELD: &str = "index.timestamp_field";
/// Over how many routing shards the documents of one routing are spread (ADR 0097).
const PARTITION_SIZE: &str = "index.routing_partition_size";
/// The alias the ISM rollover action rolls over (ADR 0016).
const ROLLOVER_ALIAS: &str = "index.plugins.index_state_management.rollover_alias";
const DEFAULT_TIMESTAMP_FIELD: &str = "@timestamp";
const MAX_RETENTION_DAYS: u16 = 3650;

/// The settings an index stores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexSettings {
    /// 1 to 1024, fixed at creation (ADR 0019). Indices from before multi-shard support have 1.
    #[serde(default = "one")]
    pub number_of_shards: u32,
    /// The routing shards that place documents ([`Placement`]), when not OpenSearch's default. Indices created before
    /// 7.7.0 with an `index.number_of_routing_shards` have none: their documents are where the default puts them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_shards: Option<u32>,
    /// `index.routing_partition_size`, when given ([`Placement`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_partition_size: Option<u32>,
    /// Stored and reported. A single node cannot hold a copy of its own shards, so replicas stay unassigned and
    /// health is `yellow` when this is above 0, as on a one-node OpenSearch (ADR 0019).
    pub number_of_replicas: u32,
    /// Stored as given; it takes effect with documents (M3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_interval: Option<String>,
    /// `index.data.retention`: documents older than this many days (1 to 3650) are deleted (ADR 0012).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention_days: Option<u16>,
    /// `index.timestamp_field`: the date field (a dotted path for an object's field) that gives a document's age;
    /// `@timestamp` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_field: Option<String>,
    /// Set by Edgewit on a rollup job's target index (ADR 0013), shown as `plugins.rollup_index`; no client sets it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rollup_index: bool,
    /// `plugins.index_state_management.rollover_alias`: the alias an ISM rollover action rolls over (ADR 0016).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollover_alias: Option<String>,
    /// `auto_expand_replicas` (`0-1`, `0-all` or `false`): the replicas follow the data nodes. Edgewit applies it as
    /// a single node does: `number_of_replicas` becomes the lower bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_expand_replicas: Option<String>,
    /// `index.default_pipeline`: the ingest pipeline a write runs when it names none; `_none` for none (ADR 0042).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_pipeline: Option<String>,
    /// `index.final_pipeline`: the ingest pipeline every write runs last (ADR 0042).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_pipeline: Option<String>,
    /// `index.unassigned.node_left.delayed_timeout`, as given: how long a cluster keeps the replicas of a node that
    /// left allocated to it (ADR 0051).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delayed_timeout: Option<String>,
    /// `index.blocks.read_only_allow_delete`: writes are refused, deletes allowed (ADR 0056).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only_allow_delete: bool,
    /// `index.routing.allocation.{require,include,exclude}.<attribute>`, by the part after `index.routing.allocation.`
    /// (ADR 0057).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub routing_allocation: std::collections::BTreeMap<String, String>,
    /// [`FOLLOWER_OF`]: the leader index of a follower index, which only replication writes to (ADR 0087).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follower_of: Option<String>,
    /// [`REPLICATION_TYPE`] `SEGMENT`: replicas copy the primary's segments instead of indexing (ADR 0100).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub segment_replication: bool,
    /// How large a query, the mappings and a document may be ([`Limits`]).
    #[serde(flatten)]
    pub limits: Limits,
    /// The settings kept only to be shown again, by their `index.` key ([`without_effect`], ADR 0104).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub without_effect: std::collections::BTreeMap<String, String>,
}

/// OpenSearch's default: one replica, no `refresh_interval` shown.
impl Default for IndexSettings {
    fn default() -> Self {
        Self {
            number_of_shards: 1,
            routing_shards: None,
            routing_partition_size: None,
            number_of_replicas: 1,
            refresh_interval: None,
            retention_days: None,
            timestamp_field: None,
            rollup_index: false,
            rollover_alias: None,
            auto_expand_replicas: None,
            default_pipeline: None,
            final_pipeline: None,
            delayed_timeout: None,
            read_only_allow_delete: false,
            routing_allocation: std::collections::BTreeMap::new(),
            follower_of: None,
            segment_replication: false,
            limits: Limits::default(),
            without_effect: std::collections::BTreeMap::new(),
        }
    }
}

impl IndexSettings {
    /// The field whose date gives a document's age: `timestamp_field`, `@timestamp` when unset.
    #[must_use]
    pub fn timestamp_field(&self) -> &str {
        self.timestamp_field
            .as_deref()
            .unwrap_or(DEFAULT_TIMESTAMP_FIELD)
    }

    /// Checks that retention, when set, has a `date` field to read ages from in `mappings`.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` naming the field.
    pub fn check_mappings(&self, mappings: &Mappings) -> Result<(), IndexError> {
        if self.retention_days.is_none() {
            return Ok(());
        }
        let field = self.timestamp_field();
        match crate::fields::lookup(mappings, field) {
            Some(FieldType::Date(_)) => Ok(()),
            _ => Err(IndexError::illegal_argument(format!(
                "[{RETENTION}] needs the timestamp field [{field}] (set by [{TIMESTAMP_FIELD}]) mapped as a \
                 date field"
            ))),
        }
    }

    /// How often the index refreshes (spec §3 D6): `refresh_interval`, `1s` when unset, `None` for `-1` (never).
    /// A value it cannot read counts as unset.
    #[must_use]
    pub fn refresh_every(&self) -> Option<Duration> {
        const DEFAULT: Duration = Duration::from_secs(1);
        match self.refresh_interval.as_deref() {
            None => Some(DEFAULT),
            Some(text) => refresh_interval(REFRESH_INTERVAL, text).unwrap_or(Some(DEFAULT)),
        }
    }

    /// How long a cluster waits for a node that left before it gives the node's replicas to other nodes:
    /// Refuses a write of documents to index `name` while it has the flood stage block (ADR 0056); deletes go on.
    ///
    /// # Errors
    ///
    /// OpenSearch's `cluster_block_exception` (429).
    pub fn writable(&self, name: &str) -> Result<(), IndexError> {
        if self.read_only_allow_delete {
            return Err(IndexError::flood_stage_blocked(name));
        }
        Ok(())
    }

    /// `delayed_timeout`, one minute when unset (ADR 0051).
    #[must_use]
    pub fn delayed_timeout(&self) -> Duration {
        self.delayed_timeout
            .as_deref()
            .and_then(time_value)
            .unwrap_or(DEFAULT_DELAYED_TIMEOUT)
    }

    /// Parses the create body's `settings` value, in plain, nested or `index.`-prefixed form. `null` is the default.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for what it refuses (`settings_exception`, `illegal_argument_exception`), and
    /// `illegal_argument_exception` for what spec §4 refuses beyond OpenSearch.
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
        let mut settings = Self::default();
        for (key, value) in flat(value) {
            settings.set(&key, value.as_deref())?;
        }
        settings.routing_shards = without_effect::routing_shards(&settings)?;
        settings.expand_replicas();
        Ok(settings)
    }

    /// Applies a `PUT /{index}/_settings` change to the settings of index `name` (uuid `uuid`) with `mappings`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a setting fixed at creation (`number_of_shards`, and
    /// `timestamp_field`, ADR 0012), those of [`IndexSettings::parse`] and of [`IndexSettings::check_mappings`].
    pub fn update(
        &mut self,
        update: &Update,
        name: &str,
        uuid: &str,
        mappings: &Mappings,
    ) -> Result<(), IndexError> {
        let fixed: Vec<&str> = update
            .0
            .iter()
            .map(|(key, _)| key.as_str())
            .filter(|key| {
                [SHARDS, TIMESTAMP_FIELD, REPLICATION_TYPE, PARTITION_SIZE].contains(key)
                    || without_effect::is_fixed(key)
            })
            .collect();
        if !fixed.is_empty() {
            return Err(IndexError::illegal_argument(format!(
                "Can't update non dynamic settings [[{}]] for open indices [[{name}/{uuid}]]",
                fixed.join(", ")
            )));
        }
        for (key, value) in &update.0 {
            self.set(key, value.as_deref())?;
        }
        self.expand_replicas();
        self.check_mappings(mappings)
    }

    /// Sets the `index.`-prefixed `key` to `value`, or back to its default for `None`.
    fn set(&mut self, key: &str, value: Option<&str>) -> Result<(), IndexError> {
        let default = Self::default();
        match (key, value) {
            (SHARDS, None) => self.number_of_shards = default.number_of_shards,
            (SHARDS, Some(value)) => {
                self.number_of_shards = Some(at_least(SHARDS, value, 1)?)
                    .filter(|shards| *shards <= crate::routing::MAX_SHARDS)
                    .ok_or_else(|| {
                        IndexError::illegal_argument(format!(
                            "Failed to parse value [{value}] for setting [{SHARDS}] must be <= {}",
                            crate::routing::MAX_SHARDS
                        ))
                    })?;
            }
            (PARTITION_SIZE, value) => {
                self.routing_partition_size = value
                    .map(|value| at_least(PARTITION_SIZE, value, 1))
                    .transpose()?;
            }
            (REPLICAS, None) => self.number_of_replicas = default.number_of_replicas,
            (REPLICAS, Some(value)) => self.number_of_replicas = at_least(REPLICAS, value, 0)?,
            (REFRESH_INTERVAL, value) => {
                if let Some(value) = value {
                    refresh_interval(REFRESH_INTERVAL, value)?;
                }
                self.refresh_interval = value.map(str::to_owned);
            }
            (REPLICATION_TYPE, value) => self.segment_replication = replicas::segment(value)?,
            (RETENTION, value) => self.retention_days = value.map(retention_days).transpose()?,
            (TIMESTAMP_FIELD, value) => self.timestamp_field = value.map(str::to_owned),
            (ROLLOVER_ALIAS, value) => self.rollover_alias = value.map(str::to_owned),
            (DEFAULT_PIPELINE, value) => self.default_pipeline = value.map(str::to_owned),
            (FINAL_PIPELINE, value) => self.final_pipeline = value.map(str::to_owned),
            (DELAYED_TIMEOUT, value) => {
                if let Some(value) = value {
                    positive_time(DELAYED_TIMEOUT, value)?;
                }
                self.delayed_timeout = value.map(str::to_owned);
            }
            (READ_ONLY_ALLOW_DELETE, value) => {
                self.read_only_allow_delete = value.map(boolean).transpose()?.unwrap_or(false);
            }
            (AUTO_EXPAND_REPLICAS, value) => {
                if let Some(value) = value {
                    auto_expand_bounds(value)?;
                }
                self.auto_expand_replicas = value.map(str::to_owned);
            }
            (key, value) if allocation_filter(key).is_some() => {
                let filter = allocation_filter(key).unwrap_or_default().to_owned();
                match value {
                    Some(value) => self.routing_allocation.insert(filter, value.to_owned()),
                    None => self.routing_allocation.remove(&filter),
                };
            }
            (key, value) if without_effect::is_known(key) => match value {
                Some(value) => {
                    without_effect::check(key, value)?;
                    self.without_effect.insert(key.to_owned(), value.to_owned());
                }
                None => _ = self.without_effect.remove(key),
            },
            (key, value) if self.limits.set(key, value)? => {}
            _ => return Err(unknown(key)),
        }
        Ok(())
    }
}

impl IndexSettings {
    /// Applies `auto_expand_replicas` as on one data node: the lower bound.
    fn expand_replicas(&mut self) {
        if let Some(Ok(Some((min, _)))) =
            self.auto_expand_replicas.as_deref().map(auto_expand_bounds)
        {
            self.number_of_replicas = min;
        }
    }
}

/// A `PUT /{index}/_settings` body: `index.`-prefixed keys and their values, `None` to reset one to its default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update(Vec<(String, Option<String>)>);

impl Update {
    /// The settings this update sets, by their `index.` key; `None` to reset one.
    #[must_use]
    pub fn entries(&self) -> &[(String, Option<String>)] {
        &self.0
    }

    /// Parses a `PUT /{index}/_settings` body: settings in plain, nested or `index.`-prefixed form, optionally
    /// wrapped in `settings`, as OpenSearch reads them.
    ///
    /// # Errors
    ///
    /// `parse_exception` for an empty body or invalid JSON, `action_request_validation_exception` when there is no
    /// setting, `settings_exception` for an unknown one, and the value errors of [`IndexSettings::parse`] for the
    /// settings that may change.
    pub fn from_body(body: &[u8]) -> Result<Self, IndexError> {
        if body.iter().all(u8::is_ascii_whitespace) {
            return Err(IndexError::parse("request body is required"));
        }
        let value: Value = serde_json::from_slice(body)
            .map_err(|err| IndexError::parse(format!("Failed to parse content to map: {err}")))?;
        let value = value.get("settings").unwrap_or(&value);
        let changes = if value.is_object() {
            flat(value)
        } else {
            Vec::new()
        };
        if changes.is_empty() {
            return Err(IndexError::validation("no settings to update"));
        }
        let mut scratch = IndexSettings::default();
        for (key, value) in &changes {
            if [SHARDS, TIMESTAMP_FIELD].contains(&key.as_str()) {
                continue;
            }
            scratch.set(key, value.as_deref())?;
        }
        Ok(Self(changes))
    }
}

/// The part of `key` after `index.routing.allocation.` when it names an allocation filter: `<group>.<attribute>`.
fn allocation_filter(key: &str) -> Option<&str> {
    let rest = key.strip_prefix(ROUTING_ALLOCATION)?;
    let (group, attribute) = rest.split_once('.')?;
    (["require", "include", "exclude"].contains(&group) && !attribute.is_empty()).then_some(rest)
}

fn unknown(key: &str) -> IndexError {
    IndexError::settings(format!(
        "unknown setting [{key}] please check that any required plugins are installed, or check the breaking \
         changes documentation for removed settings"
    ))
}

/// `value`'s settings with `index.`-prefixed keys; `None` for a JSON `null`.
fn flat(value: &Value) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    flatten("", value, &mut out);
    out.into_iter()
        .map(|(key, value)| {
            let key = if key.starts_with("index.") {
                key
            } else {
                format!("index.{key}")
            };
            (key, value)
        })
        .collect()
}

/// Settings as OpenSearch reads them: nested objects join their keys with `.`, and every value is a string (a JSON
/// number `1` and `"1"` are the same setting).
fn flatten(prefix: &str, value: &Value, out: &mut Vec<(String, Option<String>)>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                let key = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&key, value, out);
            }
        }
        Value::String(text) => out.push((prefix.to_owned(), Some(text.clone()))),
        Value::Null => out.push((prefix.to_owned(), None)),
        other => out.push((prefix.to_owned(), Some(other.to_string()))),
    }
}

fn one() -> u32 {
    1
}

/// `index.data.retention` as a number of days, with Amazon OpenSearch Serverless's messages.
fn retention_days(value: &str) -> Result<u16, IndexError> {
    let days: i64 = value.parse().map_err(|_| {
        IndexError::illegal_argument("Data retention must be a valid integer representing days")
    })?;
    u16::try_from(days)
        .ok()
        .filter(|days| (1..=MAX_RETENTION_DAYS).contains(days))
        .ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "Data retention days must be between 1 and {MAX_RETENTION_DAYS}"
            ))
        })
}

/// An integer setting with OpenSearch's lower bound and its messages.
fn at_least(key: &str, value: &str, min: u32) -> Result<u32, IndexError> {
    whole::<i32, u32>(key, value, min)
}

/// `value` read as a Java number `J`, of at least `min`.
fn whole<J: FromStr, N: TryFrom<J> + Display + PartialOrd + Copy>(
    key: &str,
    value: &str,
    min: N,
) -> Result<N, IndexError> {
    let parsed: J = value.parse().map_err(|_| {
        IndexError::illegal_argument(format!(
            "Failed to parse value [{value}] for setting [{key}]"
        ))
        .with_caused_by(IndexError::number_format(value))
    })?;
    N::try_from(parsed)
        .ok()
        .filter(|parsed| *parsed >= min)
        .ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "Failed to parse value [{value}] for setting [{key}] must be >= {min}"
            ))
        })
}

/// A boolean setting with OpenSearch's message.
fn boolean(value: &str) -> Result<bool, IndexError> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(IndexError::illegal_argument(format!(
            "Failed to parse value [{other}] as only [true] or [false] are allowed."
        ))),
    }
}

pub mod defaults;
mod follower;
mod limits;
pub mod placement;
mod replicas;
mod time;
mod without_effect;

pub use limits::Limits;
pub use replicas::REPLICATION_TYPE;
use replicas::auto_expand_bounds;
pub use without_effect::HIDDEN;

#[cfg(test)]
mod tests;
