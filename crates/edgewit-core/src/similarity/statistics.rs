//! What a formula knows of a word, of the texts with it and of all texts.

use num_traits::AsPrimitive;

use super::{
    Formula, Length,
    formulas::{dirichlet, jelinek_mercer},
    scripted::Seen,
};
use crate::{
    error::IndexError,
    search::bm25::{Stats, byte4_to_int},
    stop,
};

/// How often a word is in the texts of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Held {
    /// The documents that hold it.
    pub documents: u64,
    /// How often they hold it together: counted only for a formula that [needs it](Formula::counts_occurrences).
    pub occurrences: u64,
}

impl Held {
    /// A word that each of `documents` has once.
    #[must_use]
    pub fn once(documents: u64) -> Self {
        Self {
            documents,
            occurrences: documents,
        }
    }
}

/// The counts of a word and of its field, as the numbers that Lucene computes with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Counts {
    pub all: Texts,
    pub word: Held,
}

/// What the texts of a field count together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Texts {
    pub documents: u64,
    pub words: u64,
    /// The different words of each text, added up: counted for a script alone.
    pub different: u64,
    pub length: Length,
}

impl Counts {
    /// The documents with text in the field.
    pub fn documents(self) -> f64 {
        self.all.documents.as_()
    }

    /// The words of the field.
    pub fn words(self) -> f64 {
        self.all.words.as_()
    }

    /// The documents with the word.
    pub fn held(self) -> f64 {
        self.word.documents.as_()
    }

    pub fn occurrences(self) -> f64 {
        self.word.occurrences.as_()
    }

    /// The length of a text, which is kept as `length`.
    pub fn length(self, length: u8) -> f64 {
        self.whole_length(length).into()
    }

    pub fn whole_length(self, length: u8) -> u32 {
        match self.all.length {
            Length::One => 1,
            Length::Places | Length::Words => byte4_to_int(length),
        }
    }

    pub fn single_words(self) -> f32 {
        self.all.words.as_()
    }

    pub fn single_occurrences(self) -> f32 {
        self.word.occurrences.as_()
    }

    /// The average length of a text.
    pub fn average(self) -> f64 {
        self.words() / self.documents()
    }

    /// The share of the word in all words.
    pub fn probability(self) -> f64 {
        (self.occurrences() + 1.0) / (self.words() + 1.0)
    }

    /// How often the word would be in a text of `length` words by chance.
    pub fn expected_in(self, length: f64) -> f64 {
        (self.occurrences() + 1.0) * length / (self.words() + 1.0)
    }

    /// The documents that would have the word if it were spread by chance.
    pub fn expected(self) -> f64 {
        let documents = self.documents();
        documents * (1.0 - ((documents - 1.0) / documents).powf(self.occurrences()))
    }

    /// How likely the word is, for the basic model `g`.
    pub fn lambda(self) -> f64 {
        let occurrences = self.occurrences() + 1.0;
        occurrences / (self.documents() + occurrences)
    }
}

/// The words of a clause, each weighed by a formula other than BM25: one word, or those of a phrase.
#[derive(Debug, Clone, PartialEq)]
pub struct Terms {
    formula: Formula,
    counts: Vec<Counts>,
    boost: f32,
    /// What a script gives for each of the words before it sees a text; none for the other formulas.
    weights: Vec<f64>,
}

impl Terms {
    /// The words that `held` counts among the texts of `all`; `None` where BM25 or the boost alone weighs them.
    #[must_use]
    pub fn of(stats: &Stats, held: &[Held], boost: f32) -> Option<Self> {
        let formula = &stats.weighing.formula;
        if !formula.counts_occurrences() {
            return None;
        }
        let all = Texts {
            documents: stats.doc_count,
            words: stats.sum_total_term_freq,
            different: stats.sum_doc_freq,
            length: stats.weighing.length,
        };
        let counts: Vec<Counts> = held.iter().map(|&word| Counts { all, word }).collect();
        let weights = match formula {
            Formula::Scripted(script) => {
                let weigh = |&counts| {
                    let weight = script.weight(counts, boost);
                    weight.unwrap_or_else(failed)
                };
                counts.iter().map(weigh).collect()
            }
            _ => Vec::new(),
        };
        Some(Self {
            formula: formula.clone(),
            counts,
            boost,
            weights,
        })
    }

    /// The score of `freq` occurrences in a text whose length is kept as `length`. A phrase scores the sum of its words, as
    /// if each were there as often as the phrase.
    #[must_use]
    pub fn score(&self, freq: f32, length: u8) -> f32 {
        if let Formula::Scripted(script) = &self.formula {
            let seen = self.seen(freq, length);
            return script.together(&seen).unwrap_or_else(failed);
        }
        let each = self
            .counts
            .iter()
            .map(|&counts| self.of_word(counts, freq, length));
        match self.counts.as_slice() {
            [_] => each.sum(),
            _ => single(each.map(f64::from).sum()),
        }
    }

    /// The words of the clause in a text, as a script sees them.
    pub(super) fn seen(&self, freq: f32, length: u8) -> Vec<Seen> {
        let words = self.counts.iter().zip(&self.weights);
        let seen = words.map(|(&counts, &weight)| Seen {
            counts,
            boost: self.boost,
            weight,
            freq,
            length: counts.whole_length(length),
        });
        seen.collect()
    }

    pub(super) fn of_word(&self, counts: Counts, freq: f32, length: u8) -> f32 {
        let (freq, length) = (f64::from(freq), counts.length(length));
        let boost = f64::from(self.boost);
        single(match &self.formula {
            Formula::Dfr(dfr) => {
                let frequency = dfr.normalization.frequency(counts, freq, length);
                boost
                    * dfr
                        .model
                        .score(counts, frequency, dfr.effect.factor(counts))
            }
            Formula::Ib(ib) => {
                let frequency = ib.normalization.frequency(counts, freq, length);
                let lambda = f64::from(ib.lambda.of(counts));
                boost * ib.distribution.score(frequency, lambda)
            }
            Formula::Dfi(measure) => boost * measure.score(counts, freq, length),
            Formula::Dirichlet { mu } => dirichlet(*mu, counts, (freq, length), boost),
            Formula::JelinekMercer { lambda } => {
                boost * jelinek_mercer(*lambda, counts, freq, length)
            }
            // The first three are not weighed here, and a script sees more.
            Formula::Bm25 { .. }
            | Formula::LegacyBm25 { .. }
            | Formula::Boost
            | Formula::Scripted(_) => boost,
        })
    }

    pub(super) fn parts(&self) -> (&Formula, &[Counts], f32) {
        (&self.formula, &self.counts, self.boost)
    }
}

/// Has the search end with the error of a script, and counts on with 0.
fn failed<T: Default>(error: IndexError) -> T {
    stop::fail(error);
    T::default()
}

/// Java's `(float)`.
pub(super) fn single(value: f64) -> f32 {
    value.as_()
}
