//! How long the memories of a container stay (ADR 0370): the rules in its `retention_policy`, and those of the cluster for
//! containers without rules of their own. What they mean for the memories is in [`crate::expiry`].

use std::collections::BTreeMap;

use edgewit_ml::{
    Refusal,
    fields::{Fields, object},
};
use serde_json::{Map, Value, json};

use crate::{
    kind::Kind,
    read::{map, number},
};

/// The name of the rules in a configuration.
pub const POLICY: &str = "retention_policy";

pub(crate) const DAYS: &str = "retention_days";
pub(crate) const COUNT: &str = "max_count";

/// What one kind of memory is limited to. A limit that was taken away is there without a number, as OpenSearch keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rule {
    limits: BTreeMap<&'static str, Option<i64>>,
}

impl Rule {
    fn read(kind: Kind, value: &Value) -> Result<Self, Refusal> {
        let fields = object(value, POLICY)?;
        let mut rule = Self::default();
        for name in [DAYS, COUNT] {
            if !fields.contains_key(name) {
                continue;
            }
            let limit = number(fields, name)?;
            if limit.is_some_and(|limit| !(1..=i64::from(i32::MAX)).contains(&limit)) {
                let reason = format!("{name} must be a positive integer or null");
                return Err(Refusal::bad(reason));
            }
            rule.limits.insert(name, limit);
        }
        if kind == Kind::History && rule.days().is_some() {
            return Err(Refusal::bad(
                "retention_days is not supported for history memory type",
            ));
        }
        Ok(rule)
    }

    /// The rule with those of `limits` that are above zero, if any is.
    fn of(limits: [(&'static str, i64); 2]) -> Option<Self> {
        let set = limits.into_iter().filter(|(_, limit)| *limit > 0);
        let limits: BTreeMap<_, _> = set.map(|(name, limit)| (name, Some(limit))).collect();
        (!limits.is_empty()).then_some(Self { limits })
    }

    /// The most days since a memory changed.
    #[must_use]
    pub fn days(&self) -> Option<i64> {
        self.limits.get(DAYS).copied().flatten()
    }

    /// The most memories, without those that are pinned.
    #[must_use]
    pub fn count(&self) -> Option<i64> {
        self.limits.get(COUNT).copied().flatten()
    }

    fn show(&self) -> Value {
        let names = [DAYS, COUNT].into_iter();
        let limits =
            names.filter_map(|name| Some((name.to_owned(), json!(self.limits.get(name)?))));
        limits.collect::<Map<_, _>>().into()
    }
}

/// The rules of a container.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Policy {
    /// It says nothing, so the rules of the cluster hold.
    #[default]
    Unset,
    /// It wants none, not even those of the cluster.
    Never,
    Rules(BTreeMap<Kind, Rule>),
}

impl Policy {
    /// The rules in the configuration `fields`.
    ///
    /// # Errors
    ///
    /// They cannot be.
    pub fn read(fields: &Fields) -> Result<Self, Refusal> {
        if fields.get(POLICY).is_some_and(Value::is_null) {
            return Ok(Self::Never);
        }
        let mut rules = BTreeMap::new();
        for (name, rule) in map(fields, POLICY)?.unwrap_or_default() {
            let kind = Kind::find(&name)
                .ok_or_else(|| Refusal::bad(format!("unknown memory type: {name}")))?;
            if kind == Kind::Working {
                return Err(Refusal::bad(
                    "Working memory retention cannot be configured directly. Working memory is deleted when its parent session expires. To control message lifetime, configure retention on \"sessions\" instead.",
                ));
            }
            rules.insert(kind, Rule::read(kind, &rule)?);
        }
        Ok(Self::of(rules))
    }

    fn of(rules: BTreeMap<Kind, Rule>) -> Self {
        if rules.is_empty() {
            Self::Unset
        } else {
            Self::Rules(rules)
        }
    }

    /// Whether it has rules.
    #[must_use]
    pub fn has_rules(&self) -> bool {
        matches!(self, Self::Rules(_))
    }

    /// Takes over what `new` says; kinds and limits that it does not name stay.
    pub(crate) fn change(&mut self, new: Self) {
        match (self, new) {
            (_, Self::Unset) => {}
            (Self::Rules(rules), Self::Rules(new)) => {
                for (kind, rule) in new {
                    rules.entry(kind).or_default().limits.extend(rule.limits);
                }
            }
            (old, new) => *old = new,
        }
    }

    /// The rule for the memories of `kind`.
    #[must_use]
    pub fn rule(&self, kind: Kind) -> Option<&Rule> {
        match self {
            Self::Rules(rules) => rules.get(&kind),
            _ => None,
        }
    }

    /// The rules as a configuration has them, `None` if it says nothing.
    #[must_use]
    pub fn show(&self) -> Option<Value> {
        self.shown(Kind::name)
    }

    /// The rules with the kinds as `name` calls them.
    pub(crate) fn shown(&self, name: fn(Kind) -> &'static str) -> Option<Value> {
        match self {
            Self::Unset => None,
            Self::Never => Some(Value::Null),
            Self::Rules(rules) => {
                let rules = rules.iter();
                let shown = rules.map(|(kind, rule)| (name(*kind).to_owned(), rule.show()));
                Some(shown.collect::<Map<_, _>>().into())
            }
        }
    }
}

/// The limits that the cluster has for containers without rules of their own. Those that are not above zero limit nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Defaults {
    pub session_days: i64,
    pub sessions: i64,
    pub facts: i64,
    pub history: i64,
}

impl Defaults {
    /// The rules that they make.
    #[must_use]
    pub fn policy(self) -> Policy {
        let rules = [
            (
                Kind::Sessions,
                [(DAYS, self.session_days), (COUNT, self.sessions)],
            ),
            (Kind::LongTerm, [(DAYS, 0), (COUNT, self.facts)]),
            (Kind::History, [(DAYS, 0), (COUNT, self.history)]),
        ];
        let rules = rules.into_iter();
        let rules = rules.filter_map(|(kind, limits)| Some((kind, Rule::of(limits)?)));
        Policy::of(rules.collect())
    }
}

/// Why the field `name` cannot be set in a cluster where all memories stay.
#[must_use]
pub fn disabled(name: &str) -> Refusal {
    Refusal::status(
        403,
        format!(
            "Cannot set {name}: the memory retention feature is not enabled. To enable it, please update the cluster setting plugins.ml_commons.memory.retention_enabled"
        ),
    )
}

#[cfg(test)]
mod tests;
