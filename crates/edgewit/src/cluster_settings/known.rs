//! The cluster settings Edgewit accepts, their defaults and the values they take.

use std::{collections::HashMap, sync::LazyLock};

use edgewit_alerting::limits as alerting;
use edgewit_core::{
    ingest,
    ism::{history, rules},
};

use super::{
    lookup::MAX_SHARDS,
    order::{DEFAULT_REFRESH, SHORTEST_REFRESH},
};
use crate::{
    alerting::{comments, teams},
    async_search::limits,
    auto_create,
    cat::limits::Table,
    contexts::limits as contexts,
    flow,
    geojson::settings as geojson,
    guards,
    ingest::models::SYSTEM_PIPELINE,
    insights::{settings as insights, slow},
    ip2geo::settings as ip2geo,
    ism::teams as index_teams,
    limits::breakers,
    logging::requests,
    ml::settings as ml,
    nodes::neural_stats,
    notifications::{limits as notifications, teams as channel_teams},
    observability::settings as observability,
    opaque_id,
    open_close::CLOSING,
    ql,
    reindex::remote,
    relevance::settings as relevance,
    search::{cancel, phases, pool, rolled_up, shard_count, timeout, whole},
    search_templates, shard_limit, snapshot_status,
    workload::{busy::settings as busy, pressure::settings as pressure, settings as workload},
};

pub(super) mod allocation;
mod check;
mod histories;
pub(super) mod old_names;
mod operations;

pub(super) use check::{check, shown};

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
    /// Which backend roles two users have to share.
    Sharing,
    /// One of these words, written like this: any other one costs OpenSearch 3.10.1 its cluster manager.
    Exactly(&'static [&'static str]),
    /// A time value such as `30s`, or `-1`.
    Time,
    /// A time value that is not negative.
    Length,
    /// A time value between these milliseconds.
    Within(u64, u64),
    /// A byte size, `0` or `-1`.
    Size,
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
    /// Names of indices, perhaps with `*`.
    Indices,
    /// One of a few words of query insights, in any case.
    Choice(insights::Choice),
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
    /// Whether a node that is short of something refuses or stops work; with OpenSearch's name of the modes.
    Mode(&'static str),
    /// A number above zero, up to this.
    AboveZero(f64),
    /// A share of a whole: a number from zero to one.
    Share,
    /// The part of a group's limit, from zero to this, at which something happens.
    Threshold(f64),
    /// When copies may move to even out what the nodes hold (ADR 0458).
    Allow,
    /// A share of the node's memory (`60%`) or a byte size (ADR 0103).
    Memory,
}

/// Whether queries run that read every word of a field, join documents or run a script (ADR 0265).
pub(super) const ALLOW_EXPENSIVE: &str = "search.allow_expensive_queries";
/// Whether searches may read fields that scripts give (ADR 0503).
pub(super) const DERIVED_FIELDS: &str = "search.derived_field.enabled";
/// The most clauses one `bool` query may have.
pub(super) const MAX_CLAUSES: &str = "indices.query.bool.max_clause_count";

/// The replicas of an index that does not say how many it has.
pub(super) const REPLICAS: &str = "cluster.default_number_of_replicas";
/// The longest query string, whether a longer one is only logged, and how deep its brackets may nest.
pub(super) const QUERY_LENGTH: &str = "search.query.max_query_string_length";
pub(super) const LONG_QUERY_LOGGED: &str = "search.query.max_query_string_length_monitor_only";
pub(super) const QUERY_DEPTH: &str = "search.query.max_query_nesting_depth";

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
pub(super) fn all() -> impl Iterator<Item = &'static (&'static str, Kind, &'static str)> {
    KNOWN
        .iter()
        .chain(allocation::KNOWN)
        .chain(histories::KNOWN)
        .chain(operations::KNOWN)
        .chain(old_names::KNOWN)
}

/// Whether answers are kept for the requests like theirs, and with how many hits at most (ADR 0466).
pub(super) const REQUESTS_KEPT: &str = "indices.requests.cache.enabled";
pub(super) const HITS_KEPT: &str = "indices.requests.cache.maximum_cacheable_size";

const KNOWN: &[(&str, Kind, &str)] = &[
    (REQUESTS_KEPT, Kind::Bool, "true"),
    (HITS_KEPT, Kind::Between(0, 10_000), "0"),
    (remote::RETRIES, Kind::Between(1, 100), "15"),
    (remote::FIRST_PAUSE, Kind::Within(50, 5000), "500ms"),
    (auto_create::SETTING, Kind::AutoCreate, "true"),
    (ql::settings::SQL_ENABLED, Kind::Bool, "true"),
    (ql::settings::PPL_ENABLED, Kind::Bool, "true"),
    (ql::datasources::ENABLED, Kind::Bool, "true"),
    (ql::datasources::LIMIT, Kind::Int(1), "20"),
    (ql::datasources::DENIED, Kind::Words, "[]"),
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
    (SYSTEM_PIPELINE, Kind::Bool, "true"),
    (Table::Indices.setting(), Kind::Int(i32::MIN), "-1"),
    (Table::Segments.setting(), Kind::Int(i32::MIN), "-1"),
    (Table::Shards.setting(), Kind::Int(i32::MIN), "-1"),
    (
        "cluster.info.update.interval",
        Kind::Within(10_000, u64::MAX),
        "30s",
    ),
    (MAX_SHARDS, Kind::Int(1), "1000"),
    (STRICT_SEARCH, Kind::Bool, "true"),
    (ADAPTIVE, Kind::Bool, "true"),
    (IGNORE_WEIGHTS, Kind::Bool, "false"),
    (DEFAULT_WEIGHT, Kind::Double(1.0), "1.0"),
    (FAIL_OPEN, Kind::Bool, "true"),
    (STRICT_WEIGHTS, Kind::Bool, "true"),
    (breakers::REQUEST.limit, Kind::Memory, "60%"),
    (breakers::REQUEST.overhead, Kind::Double(0.0), "1.0"),
    (breakers::FIELDDATA.limit, Kind::Memory, "40%"),
    (breakers::FIELDDATA.overhead, Kind::Double(0.0), "1.03"),
    (breakers::IN_FLIGHT.limit, Kind::Memory, "100%"),
    (breakers::IN_FLIGHT.overhead, Kind::Double(0.0), "2.0"),
    (breakers::TOTAL, Kind::Memory, "70%"),
    (MAX_CLAUSES, Kind::Int(1), "1024"),
    (ALLOW_EXPENSIVE, Kind::Bool, "true"),
    (DERIVED_FIELDS, Kind::Bool, "true"),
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
    (opaque_id::LENGTH, Kind::Between(16, 1024), "128"),
    (requests::INCLUDE, Kind::Words, "[]"),
    (requests::EXCLUDE, Kind::Words, "[]"),
    (search_templates::MOST, Kind::Int(1), "1024"),
    (snapshot_status::MOST, Kind::Int(1), "200000"),
    (rules::ENABLED, Kind::Bool, "true"),
    (rules::EVERY, Kind::Int(1), "5"),
    (history::ENABLED, Kind::Bool, "true"),
    (history::MOST, Kind::AtLeast(0), "2500000"),
    (history::OLDEST, Kind::Length, "24h"),
    (history::EVERY, Kind::Length, "8h"),
    (history::KEPT, Kind::Length, "30d"),
    (history::SHARDS, Kind::Int(i32::MIN), "1"),
    (history::REPLICAS, Kind::Int(i32::MIN), "1"),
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
    (alerting::CLUSTERS, Kind::Bool, "true"),
    (alerting::PPL_TRIGGERS, Kind::Between(0, 10), "10"),
    (alerting::PPL_PATIENCE, Kind::Length, "30s"),
    (alerting::PPL_QUERY, Kind::Int(0), "2000"),
    (alerting::PPL_ROWS, Kind::Int(1), "10000"),
    (alerting::PPL_SHOWN, Kind::Int(0), "3000"),
    (alerting::PPL_SUBJECT, Kind::Int(100), "1000"),
    (alerting::PPL_MESSAGE, Kind::Int(1000), "3000"),
    (teams::FILTER, Kind::Bool, "false"),
    (teams::STRATEGY, Kind::Sharing, "intersect"),
    (index_teams::FILTER, Kind::Bool, "false"),
    (index_teams::SNAPSHOT_FILTER, Kind::Bool, "false"),
    (channel_teams::FILTER, Kind::Bool, "false"),
    (channel_teams::STRATEGY, Kind::Sharing, "intersect"),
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
    (
        insights::GROUP_BY,
        Kind::Choice(insights::Choice::Group),
        "none",
    ),
    (insights::MOST_GROUPS, Kind::Between(0, 10_000), "100"),
    (insights::BY_NAME, Kind::Bool, "true"),
    (insights::BY_TYPE, Kind::Bool, "true"),
    (insights::EXCLUDED, Kind::Indices, "[]"),
    (
        insights::FILTER,
        Kind::Choice(insights::Choice::Filter),
        "none",
    ),
    (insights::SINK, Kind::Choice(insights::Choice::Sink), "none"),
    (insights::DAYS, Kind::Between(0, 180), "7"),
    (insights::RECOMMENDATIONS[0], Kind::Bool, "true"),
    (insights::RECOMMENDATIONS[1], Kind::Share, "0.5"),
    (insights::RECOMMENDATIONS[2], Kind::Between(1, 100), "10"),
    (insights::RECOMMENDATIONS[3], Kind::Words, "[]"),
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
    (busy::MODE, Kind::Mode(busy::MODES), "disabled"),
    (busy::CPU_MODE, Kind::Mode(busy::MODES), "disabled"),
    (busy::IO_MODE, Kind::Mode(busy::MODES), "disabled"),
    (busy::SEARCH_CPU, Kind::AtLeast(i64::MIN), "95"),
    (busy::SEARCH_IO, Kind::AtLeast(i64::MIN), "95"),
    (busy::INDEXING_CPU, Kind::AtLeast(i64::MIN), "95"),
    (busy::INDEXING_IO, Kind::AtLeast(i64::MIN), "95"),
    (busy::CPU_WINDOW, Kind::Length, busy::WINDOW),
    (busy::MEMORY_WINDOW, Kind::Length, busy::WINDOW),
    (busy::IO_WINDOW, Kind::Length, busy::LONG_WINDOW),
    (pressure::MODE, Kind::Mode(pressure::MODES), "monitor_only"),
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

/// The default of a known setting.
pub(super) fn default_of(name: &str) -> &'static str {
    // Each search reads some.
    static DEFAULTS: LazyLock<HashMap<&str, &str>> =
        LazyLock::new(|| all().map(|(name, _, default)| (*name, *default)).collect());
    DEFAULTS.get(name).copied().unwrap_or_default()
}
