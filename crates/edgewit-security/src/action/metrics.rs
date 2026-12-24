//! Writing metrics (ADRs 0175, 0190), which needs what a `_bulk` into the same index does.

use super::{Access, Required};

/// The data stream of metrics whose request names no index.
pub const METRICS: &str = "metrics-otel-v1";

/// Whether an endpoint takes metrics, by the segments of its path without an index.
pub(super) fn take(segments: &[&str]) -> bool {
    matches!(
        segments,
        ["_otlp", "v1", "metrics"] | ["_prometheus", "api", "v1", "write"]
    )
}

pub(super) fn writes(target: &str) -> Access {
    Access::Check(Required {
        cluster: vec!["indices:data/write/bulk"],
        indices: vec![("indices:data/write/bulk[s]", target.to_owned())],
        creates: true,
        ..Required::default()
    })
}
