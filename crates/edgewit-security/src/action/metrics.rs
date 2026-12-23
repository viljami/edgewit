//! Writing metrics (ADR 0175), which needs what a `_bulk` into the same index does.

use super::{Access, Required};

/// The data stream of metrics whose request names no index.
pub const METRICS: &str = "metrics-otel-v1";

pub(super) fn writes(target: &str) -> Access {
    Access::Check(Required {
        cluster: vec!["indices:data/write/bulk"],
        indices: vec![("indices:data/write/bulk[s]", target.to_owned())],
        creates: true,
        ..Required::default()
    })
}
