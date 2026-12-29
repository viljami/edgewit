//! Where shard copies go: `cluster.routing.allocation.*` and `cluster.routing.rebalance.*`.

use edgewit_cluster::state::{balancing, copying, enable, limit};

use super::Kind;
use crate::{cluster::recovery::limits, cluster_settings::effect};

/// These settings, with OpenSearch 3.10.1's defaults.
pub(super) const KNOWN: &[(&str, Kind, &str)] = &[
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
    (balancing::SHARD, Kind::Double(0.0), "0.45"),
    (balancing::INDEX, Kind::Double(0.0), "0.55"),
    (balancing::THRESHOLD, Kind::Double(0.0), "1.0"),
    (balancing::PRIMARIES_OF_INDEX, Kind::Bool, "false"),
    (balancing::PRIMARIES, Kind::Bool, "false"),
    (balancing::BUFFER, Kind::Double(0.0), "0.1"),
    (balancing::PENALTY, Kind::AtLeast(0), "10"),
    (balancing::ALLOW, Kind::Allow, "indices_all_active"),
    (balancing::AT_ONCE, Kind::Int(-1), "2"),
    (
        balancing::FIRST,
        Kind::OneOf(&["no_preference", "primary_first", "replica_first"]),
        "no_preference",
    ),
    (balancing::PRIMARY_FIRST, Kind::Bool, "false"),
    (balancing::BY_HOST, Kind::Bool, "false"),
    (copying::AT_ONCE, Kind::Int(0), "2"),
    (copying::TAKEN, Kind::Int(0), "2"),
    (copying::SENT, Kind::Int(0), "2"),
    (copying::MOVING, Kind::Int(-1), "-1"),
    (limits::RATE, Kind::Size, "41943040b"),
    (limits::RATE_OF_SEGMENTS, Kind::Size, "-1b"),
    (effect::EVEN_COPIES, Kind::Bool, "false"),
    (effect::DELAYED, Kind::Length, "1m"),
];

/// The setting whose value the setting `name` has while nobody set `name`.
pub fn wider(name: &str) -> Option<&'static str> {
    [copying::TAKEN, copying::SENT]
        .contains(&name)
        .then_some(copying::AT_ONCE)
}
