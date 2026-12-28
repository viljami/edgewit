//! The cluster settings Edgewit accepts, their defaults and the values they take.

use edgewit_alerting::limits as alerting;
use edgewit_cluster::state::{disk::Watermark, enable, limit};
use edgewit_core::{
    aggs::render::java_double, ingest, ism::rules, java_number, java_regex::JavaRegex, setting,
    settings::slow_logs, units,
};

use super::{
    lookup::MAX_SHARDS,
    order::{DEFAULT_REFRESH, SHORTEST_REFRESH},
};
use crate::{
    alerting::comments,
    async_search::limits,
    auto_create,
    cat::limits::Table,
    contexts::limits as contexts,
    error::OpenSearchError,
    flow,
    geojson::settings as geojson,
    guards,
    insights::{settings as insights, slow},
    ip2geo::settings as ip2geo,
    memory,
    ml::settings as ml,
    nodes::neural_stats,
    notifications::limits as notifications,
    observability::settings as observability,
    open_close::CLOSING,
    ql,
    relevance::settings as relevance,
    search::{cancel, phases, pool, rolled_up, shard_count, timeout, whole},
    shard_limit,
    workload::{pressure::settings as pressure, settings as workload},
};

/// How a setting's value is checked.
#[derive(Debug, Clone, Copy)]
pub(super) enum Kind {
    Bool,
    /// A whole number at least this, no larger than Java's `int`.
    Int(i32),
    /// A level of a slow log.
    Level,
    /// A whole number at least this, no larger than Java's `long`.
    AtLeast(i64),
    /// A whole number from the first to the second.
    Between(i32, i32),
    /// A number at least this.
    Double(f64),
    /// One of these words.
    OneOf(&'static [&'static str]),
    /// One of these words, written like this: any other one costs OpenSearch 3.10.1 its cluster manager.
    Exactly(&'static [&'static str]),
    /// A time value such as `30s`, or `-1`.
    Time,
    /// A time value that is not negative.
    Length,
    /// `true`, `false` or a list of index patterns (ADR 0124).
    AutoCreate,
    /// Only `false`: Edgewit does not have what `true` turns on.
    Off,
    /// A list of regular expressions (ADR 0340).
    Expressions,
    /// One regular expression.
    Expression,
    /// A list of words.
    Words,
    /// A list of networks and addresses (ADR 0441).
    Networks,
    /// Any text: a byte size or a percentage.
    Text,
    /// A disk watermark: a percentage, a ratio or a byte size (ADR 0054).
    Watermark,
    /// How long a window of the top searches lasts.
    Window,
    /// None, or 2 to 10 minutes.
    Idle,
    /// The mode of the workload groups.
    WorkloadMode,
    /// Whether search backpressure stops searches.
    PressureMode,
    /// A number above zero, up to this.
    AboveZero(f64),
    /// A share of a whole: a number from zero to one.
    Share,
    /// The part of a group's limit, from zero to this, at which something happens.
    Threshold(f64),
    /// A share of the node's memory (`60%`) or a byte size (ADR 0103).
    Memory,
}

/// Whether queries run that read every word of a field, join documents or run a script (ADR 0265).
pub(super) const ALLOW_EXPENSIVE: &str = "search.allow_expensive_queries";
/// The most clauses one `bool` query may have.
pub(super) const MAX_CLAUSES: &str = "indices.query.bool.max_clause_count";

/// The replicas of an index that does not say how many it has.
pub(super) const REPLICAS: &str = "cluster.default_number_of_replicas";
/// The longest query string, whether a longer one is only logged, and how deep its brackets may nest.
pub(super) const QUERY_LENGTH: &str = "search.query.max_query_string_length";
pub(super) const LONG_QUERY_LOGGED: &str = "search.query.max_query_string_length_monitor_only";
pub(super) const QUERY_DEPTH: &str = "search.query.max_query_nesting_depth";

/// The most memory the running searches may keep together.
pub(super) const REQUEST_LIMIT: &str = "indices.breaker.request.limit";

/// Whether a search without a preference reads only the copies that only search, of an index that has them (ADR 0144).
pub const STRICT_SEARCH: &str = "cluster.routing.search_replica.strict";

/// Whether a search without a preference reads the copies likely to answer first (ADR 0210).
pub const ADAPTIVE: &str = "cluster.routing.use_adaptive_replica_selection";

/// Whether weighted routing (ADR 0211) is out of effect, although weights are set.
pub const IGNORE_WEIGHTS: &str = "cluster.routing.ignore_weighted_routing";

/// The weight of a node without the attribute the weights are for.
pub const DEFAULT_WEIGHT: &str = "cluster.routing.weighted.default_weight";

/// Whether a search reads a copy of weight 0 when no other is left.
pub const FAIL_OPEN: &str = "cluster.routing.weighted.fail_open";

/// Whether weights refuse a preference that names nodes.
pub const STRICT_WEIGHTS: &str = "cluster.routing.weighted.strict";

/// The settings Edgewit accepts, with OpenSearch 3.10.1's defaults.
pub(super) const KNOWN: &[(&str, Kind, &str)] = &[
    (auto_create::SETTING, Kind::AutoCreate, "true"),
    (ql::settings::SQL_ENABLED, Kind::Bool, "true"),
    (ql::settings::PPL_ENABLED, Kind::Bool, "true"),
    (ql::limits::ROWS, Kind::Int(0), "10000"),
    (ql::limits::SHOWS_LISTS, Kind::Bool, "true"),
    (ql::limits::KEEP_ALIVE, Kind::Length, "1m"),
    // OpenSearch's default is 50000, and a join leaves the rest out without a word (ADR 0409, ADR 0446).
    (ql::limits::JOIN_ROWS, Kind::Int(i32::MIN), "0"),
    (ql::limits::LISTED_ROWS, Kind::Int(i32::MIN), "0"),
    (ql::limits::VALUES, Kind::Int(i32::MIN), "0"),
    (ql::limits::MATCHES, Kind::Int(1), "10"),
    (ql::limits::ALL_JOINS, Kind::Bool, "false"),
    (
        ql::limits::METHOD,
        Kind::OneOf(&["simple_pattern", "brain"]),
        "SIMPLE_PATTERN",
    ),
    (
        ql::limits::MODE,
        Kind::OneOf(&["label", "aggregation"]),
        "LABEL",
    ),
    (ql::limits::SAMPLES, Kind::Int(0), "10"),
    (ql::limits::BUFFER, Kind::Int(50_000), "100000"),
    (ql::limits::NUMBERED, Kind::Bool, "false"),
    (guards::REQUIRES_NAME, Kind::Bool, "false"),
    (guards::READ_ONLY, Kind::Bool, "false"),
    (guards::ALLOW_DELETE, Kind::Bool, "false"),
    (guards::CREATE_INDEX, Kind::Bool, "false"),
    (REPLICAS, Kind::Int(i32::MIN), "1"),
    (DEFAULT_REFRESH, Kind::Time, "1s"),
    (SHORTEST_REFRESH, Kind::Length, "0ms"),
    (shard_limit::IGNORES_DOTS, Kind::Bool, "false"),
    (shard_limit::TOGETHER, Kind::Int(-1), "-1"),
    (CLOSING, Kind::Bool, "true"),
    (ingest::limit::SETTING, Kind::Int(1), "2147483647"),
    (Table::Indices.setting(), Kind::Int(i32::MIN), "-1"),
    (Table::Segments.setting(), Kind::Int(i32::MIN), "-1"),
    (Table::Shards.setting(), Kind::Int(i32::MIN), "-1"),
    ("cluster.info.update.interval", Kind::Time, "30s"),
    (MAX_SHARDS, Kind::Int(1), "1000"),
    (STRICT_SEARCH, Kind::Bool, "true"),
    (ADAPTIVE, Kind::Bool, "true"),
    (IGNORE_WEIGHTS, Kind::Bool, "false"),
    (DEFAULT_WEIGHT, Kind::Double(1.0), "1.0"),
    (FAIL_OPEN, Kind::Bool, "true"),
    (STRICT_WEIGHTS, Kind::Bool, "true"),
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
        enable::ALLOCATION,
        Kind::OneOf(&["all", "primaries", "new_primaries", "none"]),
        "all",
    ),
    (
        enable::REBALANCE,
        Kind::OneOf(&["all", "primaries", "replicas", "none"]),
        "all",
    ),
    (limit::CLUSTER, Kind::Int(-1), "-1"),
    (REQUEST_LIMIT, Kind::Memory, "60%"),
    (MAX_CLAUSES, Kind::Int(1), "1024"),
    (ALLOW_EXPENSIVE, Kind::Bool, "true"),
    (QUERY_LENGTH, Kind::Int(1), "32000"),
    (LONG_QUERY_LOGGED, Kind::Bool, "false"),
    (QUERY_DEPTH, Kind::Between(1, 400), "200"),
    (
        shard_count::SETTING,
        Kind::AtLeast(1),
        "9223372036854775807",
    ),
    (contexts::DEFAULT_KEEP_ALIVE, Kind::Length, "5m"),
    (contexts::SCROLL_KEEP_ALIVE, Kind::Length, "24h"),
    (contexts::PIT_KEEP_ALIVE, Kind::Length, "24h"),
    (contexts::SCROLLS, Kind::Int(0), "500"),
    (contexts::PITS, Kind::Int(0), "300"),
    (slow::LEVEL, Kind::Level, "TRACE"),
    (slow::WARN, Kind::Time, "-1"),
    (slow::INFO, Kind::Time, "-1"),
    (slow::DEBUG, Kind::Time, "-1"),
    (slow::TRACE, Kind::Time, "-1"),
    (whole::PARTIAL, Kind::Bool, "true"),
    (timeout::DEFAULT, Kind::Time, "-1"),
    (cancel::DEFAULT, Kind::Time, "-1"),
    (phases::DEFAULT, Kind::Bool, "false"),
    ("search.max_buckets", Kind::Int(0), "65535"),
    (pool::QUEUE_SIZE, Kind::Int(i32::MIN), "1000"),
    (neural_stats::ENABLED, Kind::Bool, "false"),
    (relevance::ENABLED, Kind::Bool, "true"),
    (relevance::SCHEDULES, Kind::Bool, "true"),
    (relevance::SCHEDULE_TIMEOUT, Kind::Time, "60m"),
    (relevance::SCHEDULE_INTERVAL, Kind::Time, "1s"),
    (relevance::STATS, Kind::Bool, "true"),
    (relevance::MOST_QUERIES, Kind::Int(i32::MIN), "1000"),
    (observability::LISTED, Kind::Int(10), "100"),
    (
        observability::ADMIN,
        Kind::Exactly(observability::ADMINS),
        "AllObservabilityObjects",
    ),
    (
        observability::FILTER_BY,
        Kind::Exactly(observability::FILTERS),
        "NoFilter",
    ),
    (
        observability::IGNORED,
        Kind::Expressions,
        observability::DEFAULT_IGNORED,
    ),
    (geojson::POINTS, Kind::Int(i32::MIN), "10000"),
    (geojson::HOLES, Kind::Int(i32::MIN), "1000"),
    (geojson::SHAPES, Kind::Int(i32::MIN), "100"),
    (geojson::DEPTH, Kind::Int(i32::MIN), "5"),
    (ip2geo::ENDPOINT, Kind::Text, ip2geo::DEFAULT_ENDPOINT),
    (ip2geo::INTERVAL, Kind::Int(1), "3"),
    (ip2geo::BATCH, Kind::Int(1), "10000"),
    (ip2geo::TIMEOUT, Kind::Time, "30s"),
    (ip2geo::CACHE, Kind::Int(0), "1000"),
    (ip2geo::DENIED, Kind::Networks, ip2geo::DEFAULT_DENIED),
    (flow::ENABLED, Kind::Bool, "true"),
    (flow::MOST, Kind::Between(0, 10_000), "1000"),
    (flow::MOST_STEPS, Kind::Between(1, 500), "50"),
    (ml::TRUSTED, Kind::Expressions, ml::DEFAULT_TRUSTED),
    (ml::PRIVATE, Kind::Bool, "false"),
    (ml::AUTO_DEPLOY, Kind::Bool, "true"),
    (ml::REMOTE, Kind::Bool, "true"),
    (ml::CONTROLLERS, Kind::Bool, "true"),
    (ml::CONVERSATIONS, Kind::Bool, "true"),
    (ml::GENERATED, Kind::Bool, "true"),
    (ml::AGENTS, Kind::Bool, "true"),
    (ml::STREAMS, Kind::Bool, "false"),
    (ml::AGENT_MEMORY, Kind::Bool, "true"),
    (ml::RETENTION, Kind::Bool, "false"),
    (ml::RETENTION_HOURS, Kind::Between(1, 168), "24"),
    (ml::RETENTION_REST, Kind::Between(1, 60), "5"),
    (ml::ORPHAN_DAYS, Kind::Between(1, 365), "7"),
    (ml::WORDS_DAYS, Kind::Between(-1, 365), "-1"),
    (ml::SESSION_DAYS, Kind::Between(-1, 3650), "-1"),
    (ml::MOST_SESSIONS, Kind::Between(-1, 1_000_000), "-1"),
    (ml::MOST_FACTS, Kind::Between(-1, 1_000_000), "-1"),
    (ml::MOST_HISTORY, Kind::Between(-1, 10_000_000), "-1"),
    (ml::MCP, Kind::Bool, "false"),
    (ml::VIA_URL, Kind::Bool, "false"),
    (ml::VIA_FILE, Kind::Bool, "false"),
    (ml::TRUSTED_URL, Kind::Text, ml::DEFAULT_TRUSTED_URL),
    (ml::ML_NODES, Kind::Bool, "true"),
    (ml::MEMORY, Kind::Int(0), "90"),
    (ml::MODEL_ACCESS, Kind::Off, "false"),
    (ml::CONNECTOR_ACCESS, Kind::Off, "false"),
    (rules::ENABLED, Kind::Bool, "true"),
    (rules::EVERY, Kind::Int(1), "5"),
    (rules::ACTIONS, Kind::Words, rules::DEFAULT_ACTIONS),
    (rules::REPOSITORIES, Kind::Words, "[]"),
    (
        rules::RESTRICTED,
        Kind::Expression,
        rules::DEFAULT_RESTRICTED,
    ),
    (rolled_up::JOBS, Kind::Bool, "true"),
    (rolled_up::REWRITES, Kind::Bool, "true"),
    (rolled_up::ALL_JOBS, Kind::Bool, "false"),
    (
        notifications::KINDS_OFFERED,
        Kind::Words,
        notifications::DEFAULT_KINDS,
    ),
    (notifications::TOOLTIPS, Kind::Bool, "true"),
    (notifications::DENIED, Kind::Words, "[]"),
    (notifications::CONNECTION, Kind::Int(i32::MIN), "5000"),
    (notifications::ANSWER, Kind::Int(i32::MIN), "50000"),
    (notifications::MAIL, Kind::Int(10_000), "10000000"),
    (notifications::HEADERS, Kind::Int(i32::MIN), "160"),
    (alerting::MONITORS, Kind::Int(i32::MIN), "1000"),
    (alerting::TRIGGERS, Kind::Between(0, 50), "10"),
    (alerting::THROTTLE, Kind::Length, "24h"),
    (alerting::MESSAGES, Kind::AtLeast(-1), "50"),
    (alerting::PATIENCE, Kind::Length, "30s"),
    (alerting::HISTORY, Kind::Bool, "true"),
    (alerting::ALERTS_KEPT, Kind::Length, "60d"),
    (alerting::FINDINGS_KEPT, Kind::Length, "60d"),
    (alerting::COMMENTS_KEPT, Kind::Length, "60d"),
    (comments::ENABLED, Kind::Bool, "true"),
    (comments::LONGEST, Kind::Int(0), "2000"),
    (comments::MOST, Kind::Int(0), "500"),
    (comments::SHOWN, Kind::Int(0), "3"),
    (limits::KEEP_ALIVE, Kind::Length, "5d"),
    (limits::RUNNING_TIME, Kind::Length, "12h"),
    (limits::WAIT, Kind::Length, "1m"),
    (limits::CONCURRENT, Kind::Int(0), "20"),
    (limits::KEEP_FAILURES, Kind::Bool, "false"),
    (insights::LATENCY[0], Kind::Bool, "true"),
    (insights::LATENCY[1], Kind::Between(1, 100), "10"),
    (insights::LATENCY[2], Kind::Window, "5m"),
    (insights::CPU[0], Kind::Bool, "true"),
    (insights::CPU[1], Kind::Between(1, 100), "10"),
    (insights::CPU[2], Kind::Window, "5m"),
    (insights::MEMORY[0], Kind::Bool, "true"),
    (insights::MEMORY[1], Kind::Between(1, 100), "10"),
    (insights::MEMORY[2], Kind::Window, "5m"),
    (insights::IDLE, Kind::Idle, "5m"),
    (insights::LONGEST_SOURCE, Kind::Int(0), "524288"),
    (workload::MODE, Kind::WorkloadMode, "monitor_only"),
    (workload::INTERVAL, Kind::Int(1000), "1000"),
    (workload::STREAK, Kind::Int(3), "3"),
    (workload::MOST, Kind::Int(i32::MIN), "100"),
    (workload::MOST_RULES, Kind::Between(10, 500), "200"),
    (workload::CPU_REJECTION, Kind::Threshold(0.9), "0.8"),
    (workload::CPU_CANCELLATION, Kind::Threshold(0.95), "0.9"),
    (workload::MEMORY_REJECTION, Kind::Threshold(0.9), "0.8"),
    (workload::MEMORY_CANCELLATION, Kind::Threshold(0.95), "0.9"),
    (pressure::MODE, Kind::PressureMode, "monitor_only"),
    (pressure::CPU, Kind::Share, "0.9"),
    (pressure::MEMORY, Kind::Share, "0.7"),
    (pressure::BREACHES, Kind::Int(1), "3"),
    (pressure::OLD_RATIO, Kind::AboveZero(1.0), "0.1"),
    (pressure::OLD_RATE, Kind::AboveZero(f64::INFINITY), "0.003"),
    (pressure::OLD_BURST, Kind::Double(1.0), "10.0"),
    (pressure::WHOLE.ratio, Kind::AboveZero(1.0), "0.1"),
    (
        pressure::WHOLE.rate,
        Kind::AboveZero(f64::INFINITY),
        "0.003",
    ),
    (pressure::WHOLE.burst, Kind::Double(1.0), "5.0"),
    (pressure::WHOLE.all, Kind::Share, "0.05"),
    (pressure::WHOLE.cpu, Kind::AtLeast(0), "30000"),
    (pressure::WHOLE.elapsed, Kind::AtLeast(0), "45000"),
    (pressure::WHOLE.memory, Kind::Share, "0.02"),
    (pressure::WHOLE.variance, Kind::Double(0.0), "2.0"),
    (pressure::WHOLE.window, Kind::Int(1), "100"),
    (pressure::PART.ratio, Kind::AboveZero(1.0), "0.1"),
    (pressure::PART.rate, Kind::AboveZero(f64::INFINITY), "0.003"),
    (pressure::PART.burst, Kind::Double(1.0), "10.0"),
    (pressure::PART.all, Kind::Share, "0.05"),
    (pressure::PART.cpu, Kind::AtLeast(0), "15000"),
    (pressure::PART.elapsed, Kind::AtLeast(0), "30000"),
    (pressure::PART.memory, Kind::Share, "0.005"),
    (pressure::PART.variance, Kind::Double(0.0), "2.0"),
    (pressure::PART.window, Kind::Int(1), "100"),
];

/// How fast OpenSearch copies a shard to another node. Edgewit refuses it (ADR 0133).
pub(super) const RECOVERY_RATE: &str = "indices.recovery.max_bytes_per_sec";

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
        Kind::Off if text == "true" => refused(format!(
            "[{name}] cannot be true: Edgewit does not limit who may use a connector or a model"
        )),
        Kind::Bool | Kind::Off => Ok(setting::boolean(text).map(|_| ())?),
        Kind::Int(min) => Ok(setting::whole(name, text, min, i32::MAX).map(|_| ())?),
        Kind::Level => Ok(slow_logs::check_level(text)?),
        Kind::AtLeast(min) => Ok(setting::whole(name, text, min, i64::MAX).map(|_| ())?),
        Kind::Between(min, max) => Ok(setting::whole(name, text, min, max).map(|_| ())?),
        Kind::Double(min) => check_double(name, text, (min, f64::MAX)),
        Kind::Share => check_double(name, text, (0.0, 1.0)),
        // OpenSearch names the setting without `cluster.routing.` and the value in upper case.
        Kind::OneOf(words) if !words.contains(&text.to_ascii_lowercase().as_str()) => {
            refused(format!(
                "Illegal {} value [{}]",
                name.trim_start_matches("cluster.routing."),
                text.to_ascii_uppercase()
            ))
        }
        Kind::Exactly(words) if !words.contains(&text) => refused(format!(
            "Failed to parse value [{text}] for setting [{name}], must be one of [{}]",
            words.join(", ")
        )),
        Kind::Memory if memory::share(text, 0).is_none() => refused(format!(
            "failed to parse setting [{name}] with value [{text}] as a size in bytes: unit is missing or unrecognized"
        )),
        Kind::Watermark if Watermark::parse(text).is_none() => refused(format!(
            "failed to parse setting [{name}] with value [{text}] as a size in bytes: unit is missing or unrecognized"
        )),
        Kind::Expression => Ok(JavaRegex::whole(text).map(|_| ())?),
        Kind::Time => Ok(units::time_value(name, text).map(|_| ())?),
        Kind::Length if units::time_value(name, text)?.is_none() => refused(format!(
            "failed to parse value [{text}] for setting [{name}], must be >= [0ms]"
        )),
        Kind::Window => insights::check_window(name, text),
        Kind::Idle => insights::check_idle(name, text),
        Kind::WorkloadMode => workload::check_mode(text),
        Kind::PressureMode => pressure::check_mode(text),
        Kind::Threshold(most) => workload::check_threshold(name, double(name, text)?, most),
        Kind::AboveZero(most) => pressure::check_above_zero(name, double(name, text)?, most),
        Kind::AutoCreate => auto_create::check(text).or_else(refused),
        _ => Ok(()),
    }
}

/// The number that `text` is.
fn double(name: &str, text: &str) -> Result<f64, OpenSearchError> {
    java_number::parse_double(text).ok_or_else(|| setting::unreadable(name, text).into())
}

/// Refuses a number under or over its limits.
fn check_double(name: &str, text: &str, (min, max): (f64, f64)) -> Result<(), OpenSearchError> {
    let number = double(name, text)?;
    let limit = if number < min {
        format!(">= {min:?}")
    } else if number > max {
        format!("<= {}", java_double(max))
    } else {
        return Ok(());
    };
    let reason = format!("Failed to parse value [{text}] for setting [{name}] must be {limit}");
    Err(OpenSearchError::illegal_argument(reason))
}
