//! What a transition waits for.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::sm::cron::times::Times;

/// The first release that knows the conditions of ADR 0307 and `error_notification`: an older node cannot read a
/// policy with them.
pub const SINCE: (u64, u64) = (23, 4);

/// A transition's condition. `Always` is an empty `conditions` object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    Always,
    MinIndexAge(String),
    MinDocCount(u64),
    MinSize(String),
    MinRolloverAge(String),
    /// The state goes on for this long.
    MinStateAge(String),
    /// Whether the index has no alias, or has one.
    NoAlias(bool),
    /// A time of the schedule has come since the index began to wait.
    Cron(Times),
    /// Edgewit's: the indices of the policy take more than this, and this index is the oldest of them, or old enough
    /// that those after it alone take more (ADR 0165).
    MaxTotalSize(String),
    /// Edgewit's: a disk with a copy of the index has less than this free, a size or a percentage, and the older
    /// indices of the policy do not make up for it (ADR 0165).
    MinFreeDisk(String),
}

impl Condition {
    /// Its name in a policy, and the first release that can read it, for those that not every release can.
    pub(crate) fn since(&self) -> Option<(&'static str, (u64, u64))> {
        Some(match self {
            Self::MinStateAge(_) => ("min_state_age", SINCE),
            Self::NoAlias(_) => ("no_alias", SINCE),
            Self::Cron(_) => ("cron", SINCE),
            Self::MaxTotalSize(_) => ("max_total_size", super::budget::SINCE),
            Self::MinFreeDisk(_) => ("min_free_disk", super::budget::SINCE),
            _ => return None,
        })
    }

    pub(super) fn render(&self) -> Value {
        match self {
            Self::Always => json!({}),
            Self::MinIndexAge(text) => json!({"min_index_age": text}),
            Self::MinDocCount(docs) => json!({"min_doc_count": docs}),
            Self::MinSize(text) => json!({"min_size": text}),
            Self::MinRolloverAge(text) => json!({"min_rollover_age": text}),
            Self::MinStateAge(text) => json!({"min_state_age": text}),
            Self::NoAlias(none) => json!({"no_alias": none}),
            Self::Cron(times) => json!({"cron": times.render()}),
            Self::MaxTotalSize(text) => json!({"max_total_size": text}),
            Self::MinFreeDisk(text) => json!({"min_free_disk": text}),
        }
    }
}
