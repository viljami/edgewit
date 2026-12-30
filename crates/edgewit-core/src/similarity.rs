//! `index.similarity.*`: how the words of an index are weighed (ADR 0272), and OpenSearch's formulas for it.
//! <https://docs.opensearch.org/3.10/im-plugin/similarity/>

use std::{collections::BTreeMap, sync::Arc};

use crate::error::IndexError;

mod define;
mod definitions;
mod explain;
pub mod formulas;
mod scripted;
mod statistics;

pub use definitions::{Definitions, PREFIX};
pub use explain::{counted, whole};
use formulas::{Dfr, Ib, Independence};
pub use scripted::Scripted;
pub use statistics::{Held, Terms};

/// How the score of a word follows from how often it is in a text, how long the text is, and how rare the word is.
#[derive(Debug, Clone, PartialEq)]
pub enum Formula {
    /// `BM25`: `k1` says how much a word that is there again adds, and `b` how much the length of a text counts.
    Bm25 { k1: f32, b: f32 },
    /// `LegacyBM25`: the same, times `1 + k1`.
    LegacyBm25 { k1: f32, b: f32 },
    /// `boolean`: the boost alone.
    Boost,
    /// `DFR`: divergence from randomness.
    Dfr(Dfr),
    /// `IB`: based on information.
    Ib(Ib),
    /// `DFI`: divergence from independence.
    Dfi(Independence),
    /// `LMDirichlet`: a language model smoothed with `mu`.
    Dirichlet { mu: f32 },
    /// `LMJelinekMercer`: a language model smoothed with `lambda`.
    JelinekMercer { lambda: f32 },
    /// `scripted`: scripts of the index.
    Scripted(Arc<Scripted>),
}

impl Default for Formula {
    /// Lucene's `BM25Similarity`.
    fn default() -> Self {
        Self::Bm25 { k1: 1.2, b: 0.75 }
    }
}

impl Formula {
    /// The `k1` and `b` of a BM25 formula.
    #[must_use]
    pub fn bm25(&self) -> Option<(f32, f32)> {
        match self {
            Self::Bm25 { k1, b } | Self::LegacyBm25 { k1, b } => Some((*k1, *b)),
            _ => None,
        }
    }

    #[must_use]
    pub fn is_scripted(&self) -> bool {
        matches!(self, Self::Scripted(_))
    }

    /// Whether it counts how often a word is in all texts together: each but BM25 and `boolean`.
    #[must_use]
    pub fn counts_occurrences(&self) -> bool {
        self.bm25().is_none() && *self != Self::Boost
    }
}

/// How long a text is to a formula.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Length {
    /// The places that its words take.
    #[default]
    Places,
    /// Its words, also those at the place of another: `discount_overlaps: false`.
    Words,
    /// One word, whatever the text: `norms: false`.
    One,
}

/// What the score of a word depends on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Weighing {
    pub formula: Formula,
    pub length: Length,
}

impl Weighing {
    /// Whether a word scores at least as much the more often it is there and the shorter the text is, to the bounds that
    /// [`impacts`](crate::search) keeps for a block of documents.
    #[must_use]
    pub fn is_bounded(&self) -> bool {
        !self.formula.counts_occurrences() && self.length != Length::Words
    }
}

/// How the fields that name a similarity are weighed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Similarity {
    pub formula: Formula,
    /// Whether a word at the place of another adds to the length of a text: `discount_overlaps: false`.
    pub counts_overlaps: bool,
}

impl Similarity {
    /// With the lengths of the texts, unless the field `has_norms` not.
    #[must_use]
    pub fn weighing(self, has_norms: bool) -> Weighing {
        Weighing {
            formula: self.formula,
            length: match (has_norms, self.counts_overlaps) {
                (false, _) => Length::One,
                (true, true) => Length::Words,
                (true, false) => Length::Places,
            },
        }
    }
}

/// The similarities that an index defines, by name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Similarities(BTreeMap<String, Similarity>);

/// None of their numbers is a `NaN`, which the settings cannot give.
impl Eq for Similarities {}

/// The name of the similarity of the fields that name none.
const DEFAULT: &str = "default";

impl Similarities {
    /// The similarity `name`, that of the fields that name none for `None`.
    #[must_use]
    pub fn get(&self, name: Option<&str>) -> Option<Similarity> {
        match name {
            None => Some(self.get(Some(DEFAULT)).unwrap_or_default()),
            Some("BM25") => Some(Similarity::default()),
            Some("boolean") => Some(Similarity {
                formula: Formula::Boost,
                counts_overlaps: false,
            }),
            Some(name) => self.0.get(name).cloned(),
        }
    }

    #[must_use]
    pub fn any_scripted(&self) -> bool {
        self.0.values().any(|one| one.formula.is_scripted())
    }

    /// Checks that the field `field` can have the similarity `name`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `mapper_parsing_exception` for a name that the index has no similarity for.
    pub fn check(&self, field: &str, name: &str) -> Result<(), IndexError> {
        match self.get(Some(name)) {
            Some(_) => Ok(()),
            None => Err(IndexError::mapper_parsing(format!(
                "Unknown Similarity type [{name}] for field [{field}]"
            ))),
        }
    }
}

#[cfg(test)]
mod tests;
