//! The cluster settings Edgewit accepts, their defaults and the values they take.

use edgewit_cluster::state::disk::Watermark;
use edgewit_core::{error::IndexError, units};

use crate::{
    auto_create,
    error::OpenSearchError,
    memory,
    search::{pool, timeout},
};

/// How a setting's value is checked.
#[derive(Debug, Clone, Copy)]
pub(super) enum Kind {
    Bool,
    /// A whole number at least this, no larger than Java's `int`.
    Int(i32),
    /// One of these words.
    OneOf(&'static [&'static str]),
    /// A time value such as `30s`, or `-1`.
    Time,
    /// `true`, `false` or a list of index patterns (ADR 0124).
    AutoCreate,
    /// Any text: a byte size or a percentage.
    Text,
    /// A disk watermark: a percentage, a ratio or a byte size (ADR 0054).
    Watermark,
    /// A share of the node's memory (`60%`) or a byte size (ADR 0103).
    Memory,
}

/// The most clauses one `bool` query may have.
pub(super) const MAX_CLAUSES: &str = "indices.query.bool.max_clause_count";

/// The most memory the running searches may keep together.
pub(super) const REQUEST_LIMIT: &str = "indices.breaker.request.limit";

/// The settings Edgewit accepts, with OpenSearch 3.10.1's defaults.
pub(super) const KNOWN: &[(&str, Kind, &str)] = &[
    (auto_create::SETTING, Kind::AutoCreate, "true"),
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
    (REQUEST_LIMIT, Kind::Memory, "60%"),
    (MAX_CLAUSES, Kind::Int(1), "1024"),
    ("indices.recovery.max_bytes_per_sec", Kind::Text, "40mb"),
    (timeout::DEFAULT, Kind::Time, "-1"),
    ("search.max_buckets", Kind::Int(0), "65535"),
    (pool::QUEUE_SIZE, Kind::Int(i32::MIN), "1000"),
];

/// The default of a known setting.
pub(super) fn default_of(name: &str) -> &'static str {
    KNOWN
        .iter()
        .find(|(known, ..)| *known == name)
        .map_or("", |(.., default)| default)
}

/// Refuses a value its setting does not take, with OpenSearch's wording.
pub(super) fn check(name: &str, kind: Kind, text: &str) -> Result<(), OpenSearchError> {
    let refused = |reason: String| Err(OpenSearchError::illegal_argument(reason));
    match kind {
        Kind::Bool if !matches!(text, "true" | "false") => refused(format!(
            "Failed to parse value [{text}] as only [true] or [false] are allowed."
        )),
        Kind::Int(min) => match text.parse::<i32>() {
            Err(_) => Err(IndexError::illegal_argument(format!(
                "Failed to parse value [{text}] for setting [{name}]"
            ))
            .with_caused_by(IndexError::number_format(text))
            .into()),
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
        Kind::Memory if memory::share(text, 0).is_none() => refused(format!(
            "failed to parse setting [{name}] with value [{text}] as a size in bytes: unit is missing or unrecognized"
        )),
        Kind::Watermark if Watermark::parse(text).is_none() => refused(format!(
            "failed to parse setting [{name}] with value [{text}] as a size in bytes: unit is missing or unrecognized"
        )),
        Kind::Time => Ok(units::time_value(name, text).map(|_| ())?),
        Kind::AutoCreate => auto_create::check(text).or_else(refused),
        _ => Ok(()),
    }
}
