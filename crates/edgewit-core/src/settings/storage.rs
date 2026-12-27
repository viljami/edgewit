//! The settings that tune how OpenSearch stores, merges, caches and recovers an index (ADR 0285). Edgewit does these by
//! itself, so they change nothing: each is checked as OpenSearch does, stored, and shown again.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use Takes::{Any, Bytes, Decimal, Flag, Long, Name, Ratio, Time, Whole};

use super::{boolean, whole};
use crate::{
    aggs::render::java_double,
    error::IndexError,
    java_number,
    units::{self, bytes_text},
};

/// What a setting takes.
#[derive(Debug, Clone, Copy)]
enum Takes {
    Flag,
    /// An `int` in this range.
    Whole(i32, i32),
    /// A `long` of at least 0.
    Long,
    /// A `double` in this range.
    Decimal(f64, f64),
    /// A size in this range, where `-1` is no limit.
    Bytes(i64, i64),
    /// A length of time, of at least this; `-1` too when there is no least.
    Time(Option<&'static str>),
    /// One of these names.
    Name(&'static [&'static str]),
    /// `true`, `false` or a number from 0 to 1.
    Ratio,
    Any,
}

/// The settings, what they take, and OpenSearch's default; empty where that depends on the machine.
const SETTINGS: &[(&str, Takes, &str)] = &[
    ("index.allocation.max_retries", Whole(0, i32::MAX), "5"),
    ("index.auto_force_merge.enabled", Flag, "true"),
    ("index.bulk.adaptive_shard_selection.enabled", Flag, "false"),
    ("index.check_pending_flush.enabled", Flag, "true"),
    ("index.compound_format", Ratio, "0.1"),
    ("index.fielddata.cache", Name(&["node", "none"]), "node"),
    ("index.flush_after_merge", Bytes(0, i64::MAX), "512mb"),
    ("index.force_memory_term_dictionary", Flag, "false"),
    ("index.format", Whole(i32::MIN, i32::MAX), "0"),
    ("index.gc_deletes", Time(None), "60s"),
    ("index.load_fixed_bitset_filters_eagerly", Flag, "true"),
    (
        "index.merge.log_byte_size_policy.max_merge_segment",
        Bytes(-1, i64::MAX),
        "5368709120b",
    ),
    (
        "index.merge.log_byte_size_policy.max_merge_segment_forced_merge",
        Bytes(-1, i64::MAX),
        "9223372036854775807b",
    ),
    (
        "index.merge.log_byte_size_policy.max_merged_docs",
        Whole(i32::MIN, i32::MAX),
        "2147483647",
    ),
    (
        "index.merge.log_byte_size_policy.merge_factor",
        Whole(2, i32::MAX),
        "10",
    ),
    (
        "index.merge.log_byte_size_policy.min_merge",
        Bytes(-1, i64::MAX),
        "16777216b",
    ),
    (
        "index.merge.log_byte_size_policy.no_cfs_ratio",
        Ratio,
        "0.1",
    ),
    (
        "index.merge.policy",
        Name(&["tiered", "log_byte_size", "default"]),
        "default",
    ),
    (
        "index.merge.policy.deletes_pct_allowed",
        Decimal(5.0, 50.0),
        "20.0",
    ),
    (
        "index.merge.policy.expunge_deletes_allowed",
        Decimal(0.0, f64::MAX),
        "10.0",
    ),
    (
        "index.merge.policy.floor_segment",
        Bytes(-1, i64::MAX),
        "16777216b",
    ),
    (
        "index.merge.policy.max_merge_at_once",
        Whole(2, i32::MAX),
        "30",
    ),
    (
        "index.merge.policy.max_merged_segment",
        Bytes(-1, i64::MAX),
        "5368709120b",
    ),
    (
        "index.merge.policy.reclaim_deletes_weight",
        Decimal(0.0, f64::MAX),
        "2.0",
    ),
    (
        "index.merge.policy.segments_per_tier",
        Decimal(2.0, f64::MAX),
        "10.0",
    ),
    ("index.merge.scheduler.auto_throttle", Flag, "true"),
    (
        "index.merge.scheduler.max_force_merge_mb_per_sec",
        Decimal(0.0, f64::INFINITY),
        "Infinity",
    ),
    (
        "index.merge.scheduler.max_merge_count",
        Whole(1, i32::MAX),
        "",
    ),
    (
        "index.merge.scheduler.max_thread_count",
        Whole(1, i32::MAX),
        "",
    ),
    ("index.merge_on_flush.enabled", Flag, "true"),
    (
        "index.merge_on_flush.max_full_flush_merge_wait_time",
        Time(Some("1ms")),
        "10s",
    ),
    (
        "index.merge_on_flush.policy",
        Name(&["default", "merge-on-flush", ""]),
        "default",
    ),
    (
        "index.optimize_doc_id_lookup.fuzzy_set.enabled",
        Flag,
        "false",
    ),
    (
        "index.optimize_doc_id_lookup.fuzzy_set.false_positive_probability",
        Decimal(0.01, 0.5),
        "0.2047",
    ),
    (AUTO_ID, Flag, ""),
    ("index.periodic_flush_interval", Time(None), "-1"),
    ("index.queries.cache.enabled", Flag, "true"),
    ("index.requests.cache.enable", Flag, "true"),
    (
        "index.search.concurrent.max_slice_count",
        Whole(0, i32::MAX),
        "",
    ),
    (
        "index.search.concurrent_segment_search.enabled",
        Flag,
        "false",
    ),
    (
        "index.search.concurrent_segment_search.mode",
        Name(&["all", "none", "auto"]),
        "none",
    ),
    ("index.search.idle.after", Time(Some("0m")), "30s"),
    (
        "index.segment_replication.publish_referenced_segments_interval",
        Time(Some("1s")),
        "10m",
    ),
    (
        "index.shard.check_on_startup",
        Name(&["true", "false", "checksum"]),
        "false",
    ),
    ("index.soft_deletes.enabled", Flag, "true"),
    ("index.soft_deletes.retention.operations", Long, "0"),
    (
        "index.soft_deletes.retention_lease.period",
        Time(Some("0ms")),
        "12h",
    ),
    (
        "index.store.fs.fs_lock",
        Name(&["native", "simple"]),
        "native",
    ),
    (
        "index.store.hybrid.nio.extensions",
        Any,
        "[\"segments_N\",\"write.lock\",\"si\",\"cfe\",\"fnm\",\"fdx\",\"fdt\",\"pos\",\"pay\",\"nvm\",\"dvm\",\"tvx\",\"tvd\",\"liv\",\"dii\",\"vem\"]",
    ),
    ("index.store.preload", Any, "[]"),
    ("index.store.stats_refresh_interval", Time(None), "10s"),
    (
        "index.store.type",
        Name(&["hybridfs", "niofs", "mmapfs", "simplefs", "fs"]),
        "",
    ),
    ("index.translog.batch_append.enabled", Flag, "false"),
    (
        "index.translog.batch_append.max_operations",
        Whole(1, 100_000),
        "1000",
    ),
    (
        "index.translog.batch_append.max_size",
        Bytes(4096, 67_108_864),
        "1mb",
    ),
    (
        "index.translog.flush_threshold_size",
        Bytes(56, i64::MAX),
        "512mb",
    ),
    (
        "index.translog.generation_threshold_size",
        Bytes(56, i64::MAX),
        "64mb",
    ),
    ("index.translog.read_forward", Flag, "false"),
    ("index.translog.retention.age", Time(None), "-1"),
    ("index.translog.retention.size", Bytes(-1, i64::MAX), "-1"),
    ("index.unreferenced_file_cleanup.enabled", Flag, "true"),
    ("index.use_compound_file", Flag, "true"),
    ("index.warmer.enabled", Flag, "true"),
];

/// Those that change only while the index is closed.
const STATIC: &[&str] = &[
    "index.check_pending_flush.enabled",
    "index.fielddata.cache",
    "index.force_memory_term_dictionary",
    "index.load_fixed_bitset_filters_eagerly",
    "index.merge.policy",
    "index.queries.cache.enabled",
    "index.shard.check_on_startup",
    "index.store.fs.fs_lock",
    "index.store.hybrid.nio.extensions",
    "index.store.preload",
    "index.store.stats_refresh_interval",
    "index.store.type",
    "index.translog.read_forward",
    "index.use_compound_file",
];

/// Those that never change.
const FINAL: [&str; 2] = ["index.format", SOFT_DELETES];
const SOFT_DELETES: &str = "index.soft_deletes.enabled";
const SHARD_SELECTION: &str = "index.bulk.adaptive_shard_selection.enabled";
const AUTO_ID: &str = "index.optimize_auto_generated_id";
/// OpenSearch leaves its highest value to Lucene.
const EXPUNGE_DELETES: &str = "index.merge.policy.expunge_deletes_allowed";
const FLOOR_SEGMENT: &str = "index.merge.policy.floor_segment";
const MAX_MERGED_SEGMENT: &str = "index.merge.policy.max_merged_segment";

fn takes(key: &str) -> Option<Takes> {
    let setting = SETTINGS.iter().find(|(name, ..)| *name == key)?;
    Some(setting.1)
}

/// Whether `key` is one of these settings.
pub(super) fn is_known(key: &str) -> bool {
    takes(key).is_some()
}

/// Whether `key` changes only while the index is closed, if at all.
pub(super) fn is_static(key: &str) -> bool {
    STATIC.contains(&key) || is_final(key)
}

/// Whether `key` is fixed at creation.
pub(super) fn is_final(key: &str) -> bool {
    FINAL.contains(&key)
}

/// The settings with a default, by their names.
pub(super) fn defaults() -> impl Iterator<Item = (&'static str, &'static str)> {
    let given = SETTINGS.iter().map(|(name, _, default)| (*name, *default));
    given.filter(|(name, default)| !default.is_empty() || *name == "index.store.type")
}

/// Checks `value` as OpenSearch does.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub(super) fn check(key: &str, value: &str) -> Result<(), IndexError> {
    let refused = |why: String| Err(IndexError::illegal_argument(why));
    match takes(key).unwrap_or(Any) {
        Any => Ok(()),
        Flag => match (key, boolean(value)?) {
            (SOFT_DELETES, false) => refused(format!(
                "Creating indices with soft-deletes disabled is no longer supported. Please do not specify a value for \
                 setting [{key}]."
            )),
            (SHARD_SELECTION, true) => refused(
                "bulk adaptive shard selection is enabled, which is not supported. Please disable bulk adaptive shard \
                 selection or set index to append-only index."
                    .to_owned(),
            ),
            (AUTO_ID, _) => refused(format!("Setting [{key}] was removed in version 7.0.0")),
            _ => Ok(()),
        },
        Whole(least, most) => match whole::<i32, i32>(key, value, least)? {
            number if number > most => refused(format!(
                "Failed to parse value [{value}] for setting [{key}] must be <= {most}"
            )),
            _ => Ok(()),
        },
        Long => whole::<i64, i64>(key, value, 0).map(drop),
        Decimal(least, most) => decimal(key, value, least, most),
        Bytes(least, most) => bytes(key, value, least, most),
        Time(least) => time(key, value, least),
        Name(names) if names.contains(&value) => Ok(()),
        Name(names) => refused(unnamed(key, value, names)),
        Ratio => ratio(value),
    }
}

/// OpenSearch's words for a `value` that is none of `names`, which are others for each setting.
fn unnamed(key: &str, value: &str, names: &[&str]) -> String {
    let listed = names.join(", ");
    match key {
        "index.fielddata.cache" => format!("failed to parse [{value}] must be one of [node,none]"),
        "index.merge.policy" => format!(
            "The setting has unsupported policy specified: {value}. Please use one of: {listed}"
        ),
        "index.merge_on_flush.policy" => format!(
            "The {key} has unsupported policy specified: {value}. Please use one of: default, merge-on-flush"
        ),
        "index.search.concurrent_segment_search.mode" => {
            format!("Setting value must be one of [{listed}]")
        }
        "index.store.fs.fs_lock" => {
            format!("unrecognized [{key}] \"{value}\": must be native or simple")
        }
        "index.store.type" => format!("Unknown store type [{value}]"),
        _ => format!("unknown value for [{key}] must be one of [{listed}] but was: {value}"),
    }
}

fn decimal(key: &str, value: &str, least: f64, most: f64) -> Result<(), IndexError> {
    let why = format!("Failed to parse value [{value}] for setting [{key}]");
    let Some(number) = java_number::parse_double(value) else {
        let cause = java_number::refusal(value);
        return Err(IndexError::illegal_argument(why).with_caused_by(cause));
    };
    let why = if number < least {
        format!("{why} must be >= {}", java_double(least))
    } else if number > most {
        format!("{why} must be <= {}", java_double(most))
    } else if key == EXPUNGE_DELETES && number > 100.0 {
        let number = java_double(number);
        format!(
            "forceMergeDeletesPctAllowed must be between 0.0 and 100.0 inclusive (got {number})"
        )
    } else {
        return Ok(());
    };
    Err(IndexError::illegal_argument(why))
}

fn bytes(key: &str, value: &str, least: i64, most: i64) -> Result<(), IndexError> {
    let size = units::byte_size(key, value)?;
    let bound = |bound: i64| match u64::try_from(bound) {
        Ok(bound @ 1..) => bytes_text(bound),
        _ => bound.to_string(),
    };
    let why = match (key, size) {
        (FLOOR_SEGMENT, -1) => "floorSegmentMB must be > 0.0 (got -9.5367431640625E-7)".to_owned(),
        (FLOOR_SEGMENT, 0) => "floorSegmentMB must be > 0.0 (got 0.0)".to_owned(),
        (MAX_MERGED_SEGMENT, -1) => {
            "maxMergedSegmentMB must be >=0 (got -9.5367431640625E-7)".to_owned()
        }
        _ if size < least => {
            let least = bound(least);
            format!("failed to parse value [{value}] for setting [{key}], must be >= [{least}]")
        }
        _ if size > most => {
            let most = bound(most);
            format!("failed to parse value [{value}] for setting [{key}], must be <= [{most}]")
        }
        _ => return Ok(()),
    };
    Err(IndexError::illegal_argument(why))
}

fn time(key: &str, value: &str, least: Option<&str>) -> Result<(), IndexError> {
    let time = units::time_value(key, value)?;
    let Some(least) = least else { return Ok(()) };
    if time >= units::time_value(key, least)? {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "failed to parse value [{value}] for setting [{key}], must be >= [{least}]"
    )))
}

fn ratio(value: &str) -> Result<(), IndexError> {
    if ["true", "false"].contains(&value.to_lowercase().as_str()) {
        return Ok(());
    }
    let Some(number) = java_number::parse_double(value) else {
        let why =
            format!("Expected a boolean or a value in the interval [0..1] but was: [{value}]");
        let cause = java_number::refusal(value);
        return Err(IndexError::illegal_argument(why).with_caused_by(cause));
    };
    // Java compares: `NaN` is neither below nor above.
    if !number.is_nan() && !(0.0..=1.0).contains(&number) {
        let number = java_double(number);
        let why = format!("NoCFSRatio must be in the interval [0..1] but was: [{number}]");
        return Err(IndexError::illegal_argument(why));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
