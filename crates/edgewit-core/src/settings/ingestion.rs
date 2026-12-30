//! The settings of an index that reads its documents from a stream (ADR 0490): `index.ingestion_source.*`.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/pull-based-ingestion/>

pub mod check;
pub mod secure;

use std::{collections::BTreeMap, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{IndexSettings, Level};
use crate::{
    error::{ErrorKind, IndexError},
    template::body::place,
};

/// What all of their names start with.
pub const PREFIX: &str = "index.ingestion_source.";

const TYPE: &str = "type";
const NONE: &str = "none";
const RESET: &str = "pointer.init.reset";
const RESET_VALUE: &str = "pointer.init.reset.value";
const ERROR_STRATEGY: &str = "error_strategy";
const MAX_BATCH: &str = "poll.max_batch_size";
const POLL_TIMEOUT: &str = "poll.timeout";
const THREADS: &str = "num_processor_threads";
const QUEUE: &str = "internal_queue_size";
const LAG_INTERVAL: &str = "pointer_based_lag_update_interval";
const MAPPER: &str = "mapper_type";
const DECODER: &str = "decoder_type";
const ALL_ACTIVE: &str = "all_active";
const WARMUP_TIMEOUT: &str = "warmup.timeout";
const WARMUP_LAG: &str = "warmup.lag_threshold";

/// What the names of settings start with that only the source, the mapper or the decoder knows.
const PARAM: &str = "param.";
const MAPPER_SETTINGS: &str = "mapper_settings.";
const DECODER_SETTINGS: &str = "decoder_settings.";

/// The most digits of a sequence number of Kinesis.
const MOST_DIGITS: usize = 129;

/// The defaults that `include_defaults` shows.
pub(super) const DEFAULTS: [(&str, &str); 14] = [
    ("index.ingestion_source.all_active", "false"),
    ("index.ingestion_source.decoder_type", "xcontent"),
    ("index.ingestion_source.error_strategy", "DROP"),
    ("index.ingestion_source.internal_queue_size", "100"),
    ("index.ingestion_source.mapper_type", "default"),
    ("index.ingestion_source.num_processor_threads", "1"),
    ("index.ingestion_source.pointer.init.reset", "LATEST"),
    ("index.ingestion_source.pointer.init.reset.value", ""),
    (
        "index.ingestion_source.pointer_based_lag_update_interval",
        "10s",
    ),
    ("index.ingestion_source.poll.max_batch_size", "1000"),
    ("index.ingestion_source.poll.timeout", "1000"),
    ("index.ingestion_source.type", "none"),
    ("index.ingestion_source.warmup.lag_threshold", "100"),
    ("index.ingestion_source.warmup.timeout", "-1"),
];

/// What the index was given, by the part of the name after [`PREFIX`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ingestion(BTreeMap<String, String>);

/// Where an index starts to read a partition, or reads on from when it is told to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Start {
    Earliest,
    Latest,
    /// The message with this offset or sequence number.
    Offset(String),
    /// The first message at or after this time, in milliseconds since 1970.
    Time(i64),
}

/// What becomes of a message that cannot be indexed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnError {
    /// It is left out.
    Drop,
    /// The index tries it again until it goes in.
    Block,
}

impl OnError {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Drop => "DROP",
            Self::Block => "BLOCK",
        }
    }
}

impl Ingestion {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether the index was given the setting `key`.
    pub(super) fn has(&self, key: &str) -> bool {
        let name = key.strip_prefix(PREFIX);
        name.is_some_and(|name| self.0.contains_key(name))
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    fn number(&self, name: &str) -> Option<u64> {
        self.get(name)?.parse().ok()
    }

    /// The settings that start with `prefix`, by the rest of their names.
    fn under<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
        let given = self.0.iter();
        given.filter_map(move |(name, value)| Some((name.strip_prefix(prefix)?, value.as_str())))
    }

    /// Whether the index reads a stream.
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.get(TYPE).is_some_and(|kind| kind != NONE)
    }

    /// Whether that stream is one of Amazon Kinesis, and not of Kafka.
    #[must_use]
    pub fn is_kinesis(&self) -> bool {
        self.get(TYPE)
            .is_some_and(|kind| kind.eq_ignore_ascii_case("kinesis"))
    }

    /// Whether `number` can be that of a message: an offset of Kafka, or a sequence number of Kinesis.
    #[must_use]
    pub fn is_number(&self, number: &str) -> bool {
        if self.is_kinesis() {
            (1..=MOST_DIGITS).contains(&number.len())
                && number.bytes().all(|digit| digit.is_ascii_digit())
        } else {
            number.parse::<i64>().is_ok()
        }
    }

    /// The parameter `name` of the source.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&str> {
        self.get(&format!("{PARAM}{name}"))
    }

    /// The parameters of the source by their names.
    pub fn params(&self) -> impl Iterator<Item = (&str, &str)> {
        self.under(PARAM)
    }

    /// Whether the index leaves out what a transaction did not commit.
    #[must_use]
    pub fn only_committed(&self) -> bool {
        let level = self.param("isolation.level");
        level.is_some_and(|level| level.eq_ignore_ascii_case("read_committed"))
    }

    /// Where the index starts to read a partition for the first time.
    ///
    /// # Errors
    ///
    /// `number_format_exception` for an offset or a time that is no number.
    pub fn start(&self) -> Result<Start, IndexError> {
        let value = self.get(RESET_VALUE).unwrap_or_default();
        let wrong = || IndexError::number_format(value);
        let reset = self.get(RESET).unwrap_or_default().to_lowercase();
        Ok(match reset.as_str() {
            "earliest" => Start::Earliest,
            "reset_by_offset" => Start::Offset(
                Some(value)
                    .filter(|value| self.is_number(value))
                    .ok_or_else(wrong)?
                    .to_owned(),
            ),
            "reset_by_timestamp" => Start::Time(value.parse().map_err(|_| wrong())?),
            _ => Start::Latest,
        })
    }

    #[must_use]
    pub fn on_error(&self) -> OnError {
        match self.get(ERROR_STRATEGY) {
            Some(given) if given.eq_ignore_ascii_case("block") => OnError::Block,
            _ => OnError::Drop,
        }
    }

    /// The most messages to index at once; at least one.
    #[must_use]
    pub fn batch(&self) -> usize {
        let given = self.number(MAX_BATCH).unwrap_or(1000);
        usize::try_from(given.max(1)).unwrap_or(usize::MAX)
    }

    /// How long to wait for a message.
    #[must_use]
    pub fn poll_timeout(&self) -> Duration {
        Duration::from_millis(self.number(POLL_TIMEOUT).unwrap_or(1000))
    }

    /// How a message says which document it is.
    #[must_use]
    pub fn mapper(&self) -> &str {
        self.get(MAPPER).unwrap_or("default")
    }

    /// The setting `name` of the mapper.
    #[must_use]
    pub fn mapper_setting(&self, name: &str) -> Option<&str> {
        self.get(&format!("{MAPPER_SETTINGS}{name}"))
    }

    /// Sets `key` to `value`, or back to its default; `false` when `key` is not one of these.
    pub(super) fn set(&mut self, key: &str, value: Option<&str>) -> Result<bool, IndexError> {
        let Some(name) = key.strip_prefix(PREFIX).filter(|name| is_known(name)) else {
            return Ok(false);
        };
        match value {
            Some(value) => {
                check::value(key, name, value)?;
                self.0.insert(name.to_owned(), value.to_owned());
            }
            None => _ = self.0.remove(name),
        }
        Ok(true)
    }

    /// Adds them to `settings`, an index's under `index`, but for the secrets.
    pub(crate) fn render(&self, settings: &mut Value) {
        let is_secret = |name: &str| {
            let param = name.strip_prefix(PARAM);
            param.is_some_and(|param| secure::SECRETS.contains(&param))
        };
        for (name, value) in self.0.iter().filter(|(name, _)| !is_secret(name)) {
            *place(&mut settings["ingestion_source"], name) = value.as_str().into();
        }
    }
}

impl IndexSettings {
    /// [`Self::allow`] for a client's write or, at [`Level::Delete`], delete of documents: an index that reads a stream takes
    /// none.
    ///
    /// # Errors
    ///
    /// Those of [`Self::allow`], and OpenSearch's `ingestion_engine_exception` (400).
    pub fn allow_client(&self, name: &str, level: Level) -> Result<(), IndexError> {
        self.allow(name, level)?;
        if !self.ingestion.is_on() {
            return Ok(());
        }
        let what = if level == Level::Delete {
            "deletion"
        } else {
            "indexing"
        };
        Err(IndexError::of(
            ErrorKind::IngestionEngineException,
            format!(
                "push-based {what} is not supported in ingestion engine, use streaming source instead"
            ),
        ))
    }

    /// Checks what a new index says of its stream as a whole.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`.
    pub fn check_ingestion(&self) -> Result<(), IndexError> {
        check::together(&self.ingestion, self.segment_replication)
    }
}

/// Whether there is a setting `name`, the part after [`PREFIX`].
fn is_known(name: &str) -> bool {
    let is_own = |prefix| name.strip_prefix(prefix).is_some_and(|own| !own.is_empty());
    [PARAM, MAPPER_SETTINGS, DECODER_SETTINGS]
        .into_iter()
        .any(is_own)
        || DEFAULTS
            .iter()
            .any(|(known, _)| known.strip_prefix(PREFIX) == Some(name))
}

/// Whether the setting `name` changes at any time.
fn is_dynamic(name: &str) -> bool {
    let dynamic = [
        ERROR_STRATEGY,
        MAX_BATCH,
        POLL_TIMEOUT,
        WARMUP_TIMEOUT,
        WARMUP_LAG,
    ];
    dynamic.contains(&name) || name.starts_with(PARAM)
}

/// Whether `key` is one of these settings that an open index keeps.
pub(super) fn is_static(key: &str) -> bool {
    let name = key.strip_prefix(PREFIX);
    name.is_some_and(|name| !is_dynamic(name))
}

/// Whether `key` is one of these settings that every index keeps.
pub(super) fn is_final(key: &str) -> bool {
    is_static(key) && key.strip_prefix(PREFIX) != Some(TYPE)
}

#[cfg(test)]
mod tests;
