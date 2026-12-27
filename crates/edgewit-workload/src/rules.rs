//! All rules of a cluster.

use std::collections::{BTreeMap, btree_map::Entry};

use edgewit_core::error::{ErrorKind, IndexError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    groups::Groups,
    rule::{Asked, Attribute, FEATURE, Rule},
};

/// How many rules an answer has.
const PAGE: usize = 50;

/// The rules, by their ids.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules(BTreeMap<String, Rule>);

/// Refuses rules for anything but workload groups.
///
/// # Errors
///
/// OpenSearch's 404.
pub fn check_feature(name: &str) -> Result<(), IndexError> {
    if name == FEATURE {
        return Ok(());
    }
    let reason = format!(
        "Couldn't find a feature type with name: {name}. Make sure you have registered it."
    );
    Err(IndexError::of(ErrorKind::ResourceNotFoundException, reason))
}

fn missing(id: &str) -> IndexError {
    let reason = format!("Rule with ID {id} not found.");
    IndexError::of(ErrorKind::ResourceNotFoundException, reason)
}

/// Which rules a request asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Only the one with this id, whatever else is asked.
    pub id: Option<String>,
    /// Only those after this id.
    pub after: Option<String>,
    /// By attribute, the values of which a rule must have one; `None` for a name that no rule has values under.
    values: BTreeMap<Attribute, Vec<Option<String>>>,
}

impl Filter {
    /// Takes the parameter `name`, unless it is about no attribute: `index_pattern=a,b` or `principal.username=bob`.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for too many values, and for an empty or a long one.
    pub fn take(&mut self, name: &str, text: &str) -> Result<bool, IndexError> {
        let (top, part) = name
            .split_once('.')
            .map_or((name, None), |(top, part)| (top, Some(part)));
        let Some(attribute) = Attribute::ALL.into_iter().find(|one| one.name() == top) else {
            return Ok(false);
        };
        let values: Vec<&str> = text.split(',').collect();
        if values.len() > crate::rule::MOST_VALUES {
            return Err(IndexError::illegal_argument(format!(
                "The attribute value length for {name} exceeds the maximum allowed of {}",
                crate::rule::MOST_VALUES
            )));
        }
        let most = crate::rule::MOST_CHARACTERS;
        if values
            .iter()
            .any(|value| value.trim().is_empty() || value.chars().count() > most)
        {
            return Err(IndexError::illegal_argument(format!(
                "Invalid attribute value for: {name} : String cannot be empty or over {most} characters."
            )));
        }
        let kept = |value: &str| match (attribute, part) {
            (Attribute::IndexPattern, None) => Some(value.to_owned()),
            (Attribute::Principal, Some(part)) => Some(format!("{part}|{value}")),
            _ => None,
        };
        let wanted = self.values.entry(attribute).or_default();
        wanted.extend(values.into_iter().map(kept));
        Ok(true)
    }

    fn has(&self, rule: &Rule) -> bool {
        self.values.iter().all(|(attribute, wanted)| {
            let values = rule.attributes.get(attribute);
            let mut wanted = wanted.iter().flatten();
            values.is_some_and(|values| wanted.any(|value| values.contains(value)))
        })
    }
}

impl Rules {
    pub fn iter(&self) -> impl Iterator<Item = &Rule> {
        self.0.values()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The answer with the first rules that `filter` asks for, in the order of their ids.
    ///
    /// # Errors
    ///
    /// OpenSearch's 404 when there is no rule with the id that is asked.
    pub fn page(&self, filter: &Filter) -> Result<Value, IndexError> {
        if let Some(id) = &filter.id {
            let rule = self.0.get(id).ok_or_else(|| missing(id))?;
            return Ok(json!({"rules": [rule.shown()]}));
        }
        let after = filter.after.as_deref().unwrap_or_default();
        let wanted = self
            .iter()
            .filter(|rule| rule.id.as_str() > after && filter.has(rule));
        let page: Vec<&Rule> = wanted.take(PAGE).collect();
        let shown: Vec<Value> = page.iter().map(|rule| rule.shown()).collect();
        let mut answer = json!({"rules": shown});
        if let Some(last) = page.get(PAGE - 1) {
            answer["search_after"] = json!([last.id]);
        }
        Ok(answer)
    }

    /// Adds the rule that `asked` describes, unless there are `most` already.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for a rule that cannot be, one too many, and one that overlaps with another.
    pub fn create(
        &mut self,
        asked: Asked,
        groups: &Groups,
        (now, most): (String, usize),
    ) -> Result<&Rule, IndexError> {
        let rule = Rule::new(asked, now)?;
        rule.check(|id| groups.get(id).is_some())?;
        if self.0.len() >= most {
            return Err(IndexError::of(
                ErrorKind::RejectedExecutionException,
                format!(
                    "This create operation will violate the cardinality limit of {most}. Please delete some stale or \
                     redundant rules first"
                ),
            ));
        }
        self.put(rule)
    }

    /// Changes the rule `id` as `asked` describes.
    ///
    /// # Errors
    ///
    /// OpenSearch's 404 without the rule, and its 400 for a change that cannot be.
    pub fn update(
        &mut self,
        id: &str,
        asked: Asked,
        groups: &Groups,
        now: String,
    ) -> Result<&Rule, IndexError> {
        let rule = self.0.get(id).ok_or_else(|| missing(id))?;
        let rule = rule.changed(asked, now);
        rule.check(|id| groups.get(id).is_some())?;
        self.put(rule)
    }

    fn put(&mut self, rule: Rule) -> Result<&Rule, IndexError> {
        let same = |other: &&Rule| other.id != rule.id && other.overlaps(&rule);
        if let Some(other) = self.iter().find(same) {
            let reason = format!("Duplicate rule exists under id {}", other.id);
            return Err(IndexError::illegal_argument(reason));
        }
        let id = rule.id.clone();
        Ok(match self.0.entry(id) {
            Entry::Occupied(mut before) => {
                before.insert(rule);
                before.into_mut()
            }
            Entry::Vacant(place) => place.insert(rule),
        })
    }

    /// Removes the rule `id`: whether there was one.
    pub fn delete(&mut self, id: &str) -> bool {
        self.0.remove(id).is_some()
    }

    /// Refuses to remove the group `name`, whose id is `id`, while rules put searches in it.
    ///
    /// # Errors
    ///
    /// OpenSearch's 500.
    pub fn check_unused(&self, name: &str, id: &str) -> Result<(), IndexError> {
        let rules = self.iter().filter(|rule| rule.group == id);
        let rules: Vec<&str> = rules.map(|rule| rule.id.as_str()).collect();
        if rules.is_empty() {
            return Ok(());
        }
        let reason = format!(
            "{name} workload group has rules with ids: [{}] .Please delete them first otherwise system will be an \
             inconsistent state.",
            rules.join(", ")
        );
        Err(IndexError::of(ErrorKind::IllegalStateException, reason))
    }
}

#[cfg(test)]
mod tests;
