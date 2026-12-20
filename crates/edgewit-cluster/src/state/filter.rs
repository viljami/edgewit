//! Shard allocation filters (ADR 0057), as OpenSearch's filter decider: `require`, `include` and `exclude` groups of
//! node attributes, set for the whole cluster (`cluster.routing.allocation.*`) and for each index
//! (`index.routing.allocation.*`). A node takes a copy only when it passes both; a copy on a node that no longer
//! passes moves off.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::Member;

/// The three groups, as OpenSearch names them.
pub const GROUPS: [&str; 3] = ["require", "include", "exclude"];

/// The filters of one level, each by attribute name (`_name`, `_id`, `_host`, `_ip`, `_host_ip`, `_publish_ip`, or a
/// `node.attr.*` name) to the values it takes, wildcards allowed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filters {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub require: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub include: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub exclude: BTreeMap<String, Vec<String>>,
}

impl Filters {
    /// The filters `settings` set under `prefix` (`cluster.routing.allocation.` or `index.routing.allocation.`):
    /// `<prefix><group>.<attribute>` to comma-separated values. An empty value sets no filter, as in OpenSearch.
    #[must_use]
    pub fn from_settings<'a>(
        prefix: &str,
        settings: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        let mut filters = Self::default();
        for (key, value) in settings {
            let Some((group, attribute)) = key
                .strip_prefix(prefix)
                .and_then(|rest| rest.split_once('.'))
            else {
                continue;
            };
            let values: Vec<String> = value
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .collect();
            let group = match group {
                "require" => &mut filters.require,
                "include" => &mut filters.include,
                "exclude" => &mut filters.exclude,
                _ => continue,
            };
            if !attribute.is_empty() && !values.is_empty() {
                group.insert(attribute.to_owned(), values);
            }
        }
        filters
    }

    /// Whether no filter is set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.require.is_empty() && self.include.is_empty() && self.exclude.is_empty()
    }

    /// Whether `member` passes: it matches every `require` filter, at least one `include` filter, and no `exclude`
    /// filter, as OpenSearch matches nodes.
    #[must_use]
    pub fn allows(&self, member: &Member) -> bool {
        (self.require.is_empty() || matches(&self.require, member, true))
            && (self.include.is_empty() || matches(&self.include, member, false))
            && (self.exclude.is_empty() || !matches(&self.exclude, member, false))
    }

    /// Why `member` fails these filters of `level` (`index` or `cluster`), as OpenSearch's filter decider says it:
    /// the first of `require`, `include` and `exclude` it fails; none when it passes.
    #[must_use]
    pub fn refusal(&self, level: &str, member: &Member) -> Option<String> {
        let (prefix, exclude) = if level == "index" {
            ("index.routing.allocation.", "exclude.")
        } else {
            ("cluster.routing.allocation.", "exclude")
        };
        if !self.require.is_empty() && !matches(&self.require, member, true) {
            let shown = show(&self.require, "AND");
            return Some(format!(
                "node does not match {level} setting [{prefix}require] filters [{shown}]"
            ));
        }
        if !self.include.is_empty() && !matches(&self.include, member, false) {
            // OpenSearch's cluster message lacks the word "match".
            let verb = if level == "index" {
                "does not match"
            } else {
                "does not"
            };
            let shown = show(&self.include, "OR");
            return Some(format!(
                "node {verb} {level} setting [{prefix}include] filters [{shown}]"
            ));
        }
        if !self.exclude.is_empty() && matches(&self.exclude, member, false) {
            let shown = show(&self.exclude, "OR");
            return Some(format!(
                "node matches {level} setting [{prefix}{exclude}] filters [{shown}]"
            ));
        }
        None
    }
}

/// Filters as OpenSearch's `DiscoveryNodeFilters.toString` prints them: `attribute:"v1 OR v2"`, comma-separated.
fn show(filters: &BTreeMap<String, Vec<String>>, op: &str) -> String {
    filters
        .iter()
        .map(|(attribute, values)| format!("{attribute}:\"{}\"", values.join(&format!(" {op} "))))
        .collect::<Vec<_>>()
        .join(",")
}

/// OpenSearch's `DiscoveryNodeFilters.match`: with `all`, every filter must match (and for a name or attribute,
/// every value); otherwise one matching value of one filter is enough.
fn matches(filters: &BTreeMap<String, Vec<String>>, member: &Member, all: bool) -> bool {
    let host = member
        .transport
        .rsplit_once(':')
        .map_or(member.transport.as_str(), |(host, _)| host);
    for (attribute, values) in filters {
        let one = |text: &str| values.iter().any(|value| glob(value, text));
        let each = |text: &str| values.iter().all(|value| glob(value, text));
        let matched = match attribute.as_str() {
            // Edgewit knows one address of a node: its host, address and publish address are all it.
            "_host" if all => each(host),
            "_ip" | "_host_ip" | "_publish_ip" | "_host" => one(host),
            "_id" if all => values.iter().all(|value| *value == member.id),
            "_id" => values.contains(&member.id),
            "_name" | "name" if all => each(&member.name),
            "_name" | "name" => one(&member.name),
            name => match member.attributes.get(name) {
                None if all => false,
                None => continue,
                Some(text) if all => each(text),
                Some(text) => one(text),
            },
        };
        if all && !matched {
            return false;
        }
        if !all && matched {
            return true;
        }
    }
    all
}

/// OpenSearch's `Regex.simpleMatch`: `*` matches any run of characters, everything else itself.
fn glob(pattern: &str, text: &str) -> bool {
    let Some((head, rest)) = pattern.split_once('*') else {
        return pattern == text;
    };
    let Some(mut left) = text.strip_prefix(head) else {
        return false;
    };
    let parts: Vec<&str> = rest.split('*').collect();
    let (last, middle) = parts.split_last().unwrap_or((&"", &[]));
    for part in middle {
        match left.find(part) {
            Some(at) => left = &left[at + part.len()..],
            None => return false,
        }
    }
    left.len() >= last.len() && left.ends_with(last)
}

#[cfg(test)]
mod tests;
