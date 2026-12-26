//! What a run removes, or would remove, from a container (ADR 0370), as OpenSearch's `_retention/_dry_run` shows it.

use serde_json::{Map, Value, json};

use crate::{
    kind::Kind,
    retention::{COUNT, DAYS, Defaults, Policy},
};

/// Why what was said goes: with its conversation, for its age, or because there is no such conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Words {
    pub cascade: u64,
    pub ttl: u64,
    pub orphan: u64,
}

/// How many memories go for each limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Gone {
    pub days: u64,
    pub count: u64,
}

impl Gone {
    /// The number for the limit `reason`.
    pub fn of(&mut self, reason: &str) -> &mut u64 {
        if reason == DAYS {
            &mut self.days
        } else {
            &mut self.count
        }
    }
}

/// Whose rules hold for a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    Container,
    Cluster,
    Nobody,
}

/// What happens to one container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    container: String,
    at: i64,
    pub from: From,
    pub policy: Policy,
    /// After how many days words go that belong to no conversation; not above zero for never.
    ttl: i64,
    /// What goes, by the kinds that a rule is about.
    pub gone: Vec<(Kind, Gone)>,
    pub words: Words,
    /// How many are old enough, but pinned.
    pub spared: u64,
    pub warnings: Vec<String>,
}

/// The name of `kind` in a report.
fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::LongTerm => "long_term",
        Kind::Working => "working_memory",
        kind => kind.name(),
    }
}

impl Report {
    /// The report on `container`, which has the rules `own`, before anything was looked at.
    #[must_use]
    pub fn new(container: &str, own: &Policy, defaults: Defaults, ttl: i64, at: i64) -> Self {
        let (from, policy) = match own {
            Policy::Rules(_) => (From::Container, own.clone()),
            Policy::Never => (From::Nobody, Policy::Unset),
            Policy::Unset => match defaults.policy() {
                Policy::Unset => (From::Nobody, Policy::Unset),
                policy => (From::Cluster, policy),
            },
        };
        Self {
            container: container.to_owned(),
            at,
            from,
            policy,
            ttl,
            gone: Vec::new(),
            words: Words::default(),
            spared: 0,
            warnings: Vec::new(),
        }
    }

    pub fn warn(&mut self, warning: &str) {
        self.warnings.push(warning.to_owned());
    }

    /// Warns if `pinned` memories of `kind` are more than all that may be there.
    pub fn check_pinned(&mut self, kind: Kind, pinned: u64, count: i64) {
        if pinned > count.unsigned_abs() {
            self.warnings.push(format!(
                "pinned count ({pinned}) exceeds max_count ({count}) for {} — container will grow unbounded",
                name(kind)
            ));
        }
    }

    /// How many memories go.
    #[must_use]
    pub fn total(&self) -> u64 {
        let gone = self.gone.iter().map(|(_, gone)| gone.days + gone.count);
        gone.sum::<u64>() + self.words.cascade + self.words.ttl + self.words.orphan
    }

    #[must_use]
    pub fn show(&self) -> Value {
        let mut policy = self.policy.shown(name).unwrap_or_else(|| json!({}));
        if self.ttl > 0 {
            policy["working_memory_ttl_days"] = self.ttl.into();
        }
        let gone = |kind: Kind| {
            let gone = self.gone.iter().find(|(of, _)| *of == kind);
            let by = gone.map_or_else(
                || json!({}),
                |(_, gone)| json!({DAYS: gone.days, COUNT: gone.count}),
            );
            let total = gone.map_or(0, |(_, gone)| gone.days + gone.count);
            (
                name(kind).to_owned(),
                json!({"total": total, "by_reason": by}),
            )
        };
        let mut would: Map<_, _> = [Kind::Sessions, Kind::LongTerm, Kind::History]
            .map(gone)
            .into_iter()
            .collect();
        let Words {
            cascade,
            ttl,
            orphan,
        } = self.words;
        would.insert(
            name(Kind::Working).to_owned(),
            json!({
                "total": cascade + ttl + orphan,
                "by_reason": {"cascade": cascade, "ttl": ttl, "orphan": orphan},
            }),
        );
        json!({
            "container_id": self.container,
            "evaluated_at": self.at,
            "policy_source": match self.from {
                From::Container => "stored",
                From::Cluster => "default",
                From::Nobody => "none",
            },
            "effective_policy": policy,
            "would_delete": would,
            "total_would_delete": self.total(),
            "pinned_would_skip": self.spared,
            "warnings": self.warnings,
        })
    }
}

#[cfg(test)]
mod tests;
