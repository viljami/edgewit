//! Workload management (ADR 0410): groups of searches that share the node's processors and memory, each up to its
//! limit. Here is what a group is and what one more search may do; the node runs the searches.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/workload-management/wlm-feature-overview/>

pub mod asked;
pub mod group;
pub mod groups;
pub mod limits;
pub mod matching;
pub mod permits;
pub mod pressure;
pub mod rule;
pub mod rules;
pub mod search_settings;
pub mod throttling;

/// The searches that no group has.
pub const DEFAULT_GROUP: &str = "DEFAULT_WORKLOAD_GROUP";
