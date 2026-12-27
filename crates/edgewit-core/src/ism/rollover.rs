//! The action `rollover` (ADR 0392): when an index is due, and what a policy and `explain` show of it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{engine::IndexStats, units};

/// The rollover action. One of `conditions` is enough, or all of one group of `any_of`; without any, an index is always
/// due.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Rollover {
    #[serde(flatten)]
    pub conditions: Conditions,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub any_of: Vec<Conditions>,
    /// Whether an index without documents waits, whatever its conditions say.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prevent_empty_rollover: bool,
    /// Whether the new index gets the aliases of the old one.
    pub copy_alias: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Conditions {
    pub min_size: Option<String>,
    pub min_doc_count: Option<u64>,
    pub min_index_age: Option<String>,
    pub min_primary_shard_size: Option<String>,
}

/// One condition, as `explain` tells of it.
struct Judged {
    name: &'static str,
    met: bool,
    told: Value,
}

impl Conditions {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn render(&self) -> Map<String, Value> {
        let given = [
            ("min_size", self.min_size.as_ref().map(|text| json!(text))),
            ("min_doc_count", self.min_doc_count.map(|docs| json!(docs))),
            (
                "min_index_age",
                self.min_index_age.as_ref().map(|text| json!(text)),
            ),
            (
                "min_primary_shard_size",
                self.min_primary_shard_size.as_ref().map(|text| json!(text)),
            ),
        ];
        given
            .into_iter()
            .filter_map(|(name, value)| Some((name.to_owned(), value?)))
            .collect()
    }

    /// Each condition judged by an index of `stats` at `now_ms`.
    fn judged(&self, stats: &IndexStats, now_ms: u64) -> Vec<Judged> {
        let mut judged = Vec::new();
        if let Some(text) = &self.min_index_age {
            let least = units::time_ms(text).unwrap_or(u64::MAX);
            let age = now_ms.saturating_sub(stats.created);
            judged.push(Judged {
                name: "min_index_age",
                met: age >= least,
                told: json!({"condition": time(least), "current": time(age), "creationDate": stats.created}),
            });
        }
        if let Some(least) = self.min_doc_count {
            let docs = stats.docs();
            judged.push(Judged {
                name: "min_doc_count",
                met: docs >= least,
                told: json!({"condition": least, "current": docs}),
            });
        }
        if let Some(text) = &self.min_size {
            let (least, bytes) = (units::bytes(text).unwrap_or(u64::MAX), stats.bytes());
            judged.push(Judged {
                name: "min_size",
                met: bytes >= least,
                told: json!({"condition": units::bytes_text(least), "current": units::bytes_text(bytes)}),
            });
        }
        if let Some(text) = &self.min_primary_shard_size {
            let least = units::bytes(text).unwrap_or(u64::MAX);
            let (shard, bytes) = stats.largest_shard();
            judged.push(Judged {
                name: "min_primary_shard_size",
                met: bytes >= least,
                told: json!({
                    "condition": units::bytes_text(least),
                    "current": units::bytes_text(bytes),
                    "shard": shard,
                }),
            });
        }
        judged
    }
}

fn time(ms: u64) -> String {
    units::time_text(i64::try_from(ms).unwrap_or(i64::MAX))
}

/// The conditions as `explain` shows them.
fn told(judged: Vec<Judged>) -> Value {
    judged
        .into_iter()
        .map(|one| (one.name.to_owned(), one.told))
        .collect::<Map<_, _>>()
        .into()
}

impl Rollover {
    /// The first release that knows all of it, when others may still run beside it: an older one would roll over
    /// at once.
    pub(super) fn since(&self) -> Option<(u64, u64)> {
        (self.prevent_empty_rollover || !self.any_of.is_empty()).then_some((24, 1))
    }

    /// Whether an index of `stats` is due at `now_ms`, and its conditions for `explain`.
    pub(super) fn judge(&self, stats: &IndexStats, now_ms: u64) -> (bool, Value) {
        if self.any_of.is_empty() {
            let judged = self.conditions.judged(stats, now_ms);
            let due = judged.is_empty() || judged.iter().any(|one| one.met);
            return (due, told(judged));
        }
        let groups = self.any_of.iter().map(|group| group.judged(stats, now_ms));
        let groups: Vec<_> = groups.collect();
        let due = groups.iter().any(|group| group.iter().all(|one| one.met));
        let shown: Vec<Value> = groups.into_iter().map(told).collect();
        (due, json!({ "any_of": shown }))
    }

    pub(super) fn render(&self) -> Value {
        let mut body = self.conditions.render();
        if !self.any_of.is_empty() {
            let groups: Vec<_> = self.any_of.iter().map(Conditions::render).collect();
            body.insert("any_of".to_owned(), json!(groups));
        }
        body.insert("copy_alias".to_owned(), json!(self.copy_alias));
        if self.prevent_empty_rollover {
            body.insert("prevent_empty_rollover".to_owned(), json!(true));
        }
        body.into()
    }
}

#[cfg(test)]
mod tests;
