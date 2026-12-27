//! Which group the rules put a search in, as OpenSearch decides it: each group gets a score for each attribute, the
//! longer the pattern that fits the higher, and the user counts before the indices.

use std::collections::{BTreeMap, BTreeSet};

use edgewit_core::aggs::values::count_f64;

use crate::{
    rule::{Attribute, Rule},
    rules::Rules,
};

/// Scores that differ by less are the same.
const SAME: f64 = 1e-6;

/// What a user's name counts, and what one of their roles does.
const OF_NAME: f64 = 1.0;
const OF_ROLE: f64 = 0.09;

/// The scores of groups for one attribute.
type Scores<'a> = BTreeMap<&'a str, f64>;

/// The values of a search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    /// `username|bob` and `role|readers` for each role; `None` when nobody signs in.
    pub principals: Option<Vec<String>>,
    /// The names and patterns of the request; none when it names no index.
    pub indices: Vec<String>,
}

/// How well `pattern` fits `value`, from 0 to 1.
fn fit(pattern: &str, value: &str) -> Option<f64> {
    if let Some(start) = pattern.strip_suffix('*') {
        let length = |text: &str| count_f64(text.chars().count() as u64);
        return (value.starts_with(start)).then(|| length(start) / length(value));
    }
    (pattern == value && !value.ends_with('*')).then_some(1.0)
}

/// The groups of the `rules` that fit the `values` of `attribute`. A rule without the attribute fits any value.
fn scores<'a>(rules: &[&'a Rule], attribute: Attribute, values: &[String]) -> Scores<'a> {
    let mut scores = Scores::new();
    for value in values {
        // Several rules may have the same pattern for a group, which counts once.
        let mut counted = BTreeSet::new();
        let weight = if attribute == Attribute::Principal && value.starts_with("role|") {
            OF_ROLE
        } else {
            OF_NAME
        };
        for rule in rules {
            let Some(patterns) = rule.attributes.get(&attribute) else {
                scores.entry(&rule.group).or_default();
                continue;
            };
            for pattern in patterns {
                if let Some(fit) = fit(pattern, value)
                    && counted.insert((pattern, &rule.group))
                {
                    *scores.entry(&rule.group).or_default() += fit * weight;
                }
            }
        }
    }
    scores
}

/// The groups among `left` with the highest score.
fn best<'a>(scores: &Scores<'a>, left: &BTreeSet<&'a str>) -> BTreeSet<&'a str> {
    let left = || scores.iter().filter(|(group, _)| left.contains(*group));
    let highest = left().map(|(_, score)| *score).fold(0.0, f64::max);
    left()
        .filter(|(_, score)| highest - **score < SAME)
        .map(|(group, _)| *group)
        .collect()
}

impl Rules {
    /// The id of the group that `search` belongs to; none when no rule fits, or when groups fit equally well.
    #[must_use]
    pub fn group_of(&self, search: &Search) -> Option<&str> {
        let mut values = vec![(Attribute::IndexPattern, &search.indices)];
        if let Some(principals) = &search.principals {
            values.insert(0, (Attribute::Principal, principals));
        }
        // Without users, a rule for some of them fits nobody.
        let fits = |rule: &&Rule| {
            search.principals.is_some() || !rule.attributes.contains_key(&Attribute::Principal)
        };
        let rules: Vec<&Rule> = self.iter().filter(fits).collect();
        let scored: Vec<Scores<'_>> = values
            .into_iter()
            .map(|(attribute, values)| scores(&rules, attribute, values))
            .collect();
        let (first, others) = scored.split_first()?;
        let mut left: BTreeSet<&str> = first.keys().copied().collect();
        left.retain(|group| others.iter().all(|scores| scores.contains_key(group)));
        for scores in &scored {
            if left.len() == 1 {
                break;
            }
            left = best(scores, &left);
        }
        if left.len() == 1 {
            left.pop_first()
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests;
