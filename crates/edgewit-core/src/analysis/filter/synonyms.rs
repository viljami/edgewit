//! The `synonym` and `synonym_graph` filters: the rules, read as Lucene 10.6's `SolrSynonymParser` and
//! `WordnetSynonymParser` read them, and what they say about a run of words.

use std::collections::HashMap;

use super::growth::Size;
use crate::{
    analysis::{
        chain::Chain,
        params::{Params, not_supported},
        refusal::Refusal,
        token::{Step, Tokens},
    },
    synonyms as sets,
};

mod graph;
mod plain;
pub mod rule;
mod rules;

pub use rules::Rules;

/// Lucene's type of a token that a rule adds.
const SYNONYM: &str = "SYNONYM";

/// Words in a row.
type Phrase = Vec<String>;

/// What stands for a phrase.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Entry {
    /// Whether the phrase itself stays.
    keeps: bool,
    phrases: Vec<Phrase>,
}

/// The rules, made of words as an analyzer gives them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Synonyms {
    entries: HashMap<Phrase, Entry>,
    /// How many words the longest phrase with an entry has, by its first word.
    longest: HashMap<String, usize>,
    /// Whether tokens say which positions they span (`synonym_graph`).
    graph: bool,
    /// Whether the rules may change (`updateable`), so that only searches can use them: what is indexed already would
    /// not follow.
    updateable: bool,
    /// The most bytes and the most tokens that take the place of one phrase.
    most: (usize, usize),
}

impl Synonyms {
    fn add(&mut self, from: &Phrase, to: &Phrase, keeps: bool) {
        let Some(first) = from.first() else { return };
        let longest = self.longest.entry(first.clone()).or_default();
        *longest = from.len().max(*longest);
        let entry = self.entries.entry(from.clone()).or_default();
        entry.keeps |= keeps;
        if !entry.phrases.contains(to) {
            entry.phrases.push(to.clone());
        }
    }

    /// Reckons what the rules can make of a text at most.
    fn measure(&mut self) {
        let sizes = self.entries.values().map(|entry| {
            let words = || entry.phrases.iter().flatten();
            (words().map(String::len).sum(), words().count())
        });
        self.most = sizes.fold((0, 0), |(bytes, words): (usize, usize), size| {
            (bytes.max(size.0), words.max(size.1))
        });
    }

    /// What it adds to `count` tokens at most.
    pub fn most(&self, count: usize) -> Size {
        let (bytes, words) = self.most;
        Size {
            count: count.saturating_mul(words),
            bytes: count.saturating_mul(bytes),
            longest: bytes,
        }
    }

    /// Whether it is `synonym_graph`.
    pub fn is_graph(&self) -> bool {
        self.graph
    }

    pub fn is_updateable(&self) -> bool {
        self.updateable
    }

    /// The entry of the longest phrase that `steps` start with, and its number of words.
    fn find(&self, steps: &[Step]) -> Option<(&Entry, usize)> {
        let (_, first) = steps.first()?;
        let longest = (*self.longest.get(&first.text)?).min(steps.len());
        (1..=longest).rev().find_map(|count| {
            let phrase: Phrase = steps[..count]
                .iter()
                .map(|(_, token)| token.text.clone())
                .collect();
            Some((self.entries.get(&phrase)?, count))
        })
    }

    pub fn apply(&self, tokens: &mut Tokens<'_>) {
        if self.entries.is_empty() {
            return;
        }
        if self.graph {
            graph::apply(self, tokens);
        } else {
            plain::apply(self, tokens);
        }
    }
}

/// A filter's rules before an analyzer has it, which gives them their words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    rules: Rules,
    graph: bool,
    updateable: bool,
    /// The analyzer that reads the rules in the place of the filter's own.
    pub analyzer: Option<String>,
}

impl Unread {
    /// The rules that `params` define.
    ///
    /// # Errors
    ///
    /// Edgewit's `illegal_argument_exception` for what only OpenSearch has, and OpenSearch's for a flag it cannot read.
    pub fn define(params: &Params, graph: bool) -> Result<Self, Refusal> {
        params.refuse(&["synonyms_path"])?;
        if params.has(sets::PARAM) {
            return Err(not_supported(
                &format!("[{}] here", sets::PARAM),
                "only a filter in the settings of an index can name a synonyms set",
            )
            .into());
        }
        Ok(Self {
            rules: Rules::define(params)?,
            graph,
            updateable: params.flag("updateable", false)?,
            analyzer: params.string("synonym_analyzer"),
        })
    }

    /// The rules in the words that `chain` makes of them.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a rule that cannot be read, or that has no words left.
    pub fn read(&self, chain: &Chain) -> Result<Synonyms, Refusal> {
        let mut synonyms = Synonyms {
            graph: self.graph,
            updateable: self.updateable,
            ..Synonyms::default()
        };
        self.rules
            .read(chain, |from, to, keeps| synonyms.add(from, to, keeps))
            .ok_or_else(|| Refusal::on_use("Failed to build synonyms"))?;
        synonyms.measure();
        Ok(synonyms)
    }
}
