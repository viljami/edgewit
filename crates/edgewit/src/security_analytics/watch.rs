//! A detector that is ready to run: the monitor that it is, and its rules.

use std::collections::{BTreeMap, HashMap};

use edgewit_alerting::monitor::Monitor;
use edgewit_core::engine::Engine;
use edgewit_siem::{Refusal, detector::Detector};
use edgewit_sigma::{document::Document, rule::Rule};
use serde_json::Value;

use super::rules;
use crate::alerting::store::StoredRule;

#[derive(Debug)]
pub struct Watch {
    pub monitor: Monitor,
    /// In the order of the queries of the monitor.
    pub rules: Vec<Rule>,
}

impl Watch {
    /// What `detector` does with those of its rules that are in `kept`.
    ///
    /// # Errors
    ///
    /// A rule cannot be read, or a name in a trigger cannot be used.
    pub fn new(detector: &Detector, kept: &BTreeMap<String, StoredRule>) -> Result<Self, Refusal> {
        let there = detector.rules.iter();
        let there = there.filter_map(|id| Some((id.as_str(), kept.get(id)?)));
        let (ids, rules): (Vec<&str>, Vec<Rule>) = there
            .map(|(id, stored)| Ok((id, rules::read(&stored.text, &stored.log_type)?)))
            .collect::<Result<Vec<_>, Refusal>>()?
            .into_iter()
            .unzip();
        let named: Vec<(&str, &Rule)> = ids.into_iter().zip(&rules).collect();
        Ok(Self {
            monitor: detector.monitor(&named)?,
            rules,
        })
    }

    /// The detector that is kept as `source`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::new`], and it cannot be read.
    pub fn read(source: &Value, kept: &BTreeMap<String, StoredRule>) -> Result<Self, Refusal> {
        Self::new(&Detector::read(source)?, kept)
    }
}

/// Rules that documents of one index are held against.
pub struct Held<'a> {
    rules: &'a [Rule],
    /// The names of the fields behind the aliases in the index.
    aliases: HashMap<String, String>,
}

impl<'a> Held<'a> {
    pub fn new(rules: &'a [Rule], engine: &Engine, index: &str) -> Self {
        let meta = engine.catalog().get(index);
        let aliases = meta.iter().flat_map(|meta| meta.mappings.aliases());
        Self {
            rules,
            aliases: aliases
                .map(|(alias, path)| (alias, path.to_owned()))
                .collect(),
        }
    }

    /// The places of the rules that the document `source` matches.
    pub fn matched(&self, source: &Value) -> Vec<usize> {
        let document = Document {
            source,
            aliases: &self.aliases,
        };
        let rules = self.rules.iter().enumerate();
        rules
            .filter(|(_, rule)| rule.matches(document))
            .map(|(at, _)| at)
            .collect()
    }
}
