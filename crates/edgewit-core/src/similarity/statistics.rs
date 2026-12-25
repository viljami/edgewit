//! What a formula knows of a word, of the texts with it and of all texts.

use num_traits::AsPrimitive;

use super::{
    Formula, Length,
    formulas::{dirichlet, jelinek_mercer},
};
use crate::search::bm25::{Stats, byte4_to_int};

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
    pub all: Stats,
    pub word: Held,
}

impl Counts {
    /// The documents with text in the field.
    pub fn documents(self) -> f64 {
        self.all.doc_count.as_()
    }

    /// The words of the field.
    pub fn words(self) -> f64 {
        self.all.sum_total_term_freq.as_()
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
        match self.all.weighing.length {
            Length::One => 1.0,
            Length::Places | Length::Words => byte4_to_int(length).into(),
        }
    }

    pub fn single_words(self) -> f32 {
        self.all.sum_total_term_freq.as_()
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
}

impl Terms {
    /// The words that `held` counts among the texts of `all`; `None` where BM25 or the boost alone weighs them.
    #[must_use]
    pub fn of(all: Stats, held: &[Held], boost: f32) -> Option<Self> {
        let formula = all.weighing.formula;
        formula.counts_occurrences().then(|| Self {
            formula,
            counts: held.iter().map(|&word| Counts { all, word }).collect(),
            boost,
        })
    }

    /// The score of `freq` occurrences in a text whose length is kept as `length`. A phrase scores the sum of its words, as
    /// if each were there as often as the phrase.
    #[must_use]
    pub fn score(&self, freq: f32, length: u8) -> f32 {
        let each = self
            .counts
            .iter()
            .map(|&counts| self.of_word(counts, freq, length));
        match self.counts.as_slice() {
            [_] => each.sum(),
            _ => single(each.map(f64::from).sum()),
        }
    }

    pub(super) fn of_word(&self, counts: Counts, freq: f32, length: u8) -> f32 {
        let (freq, length) = (f64::from(freq), counts.length(length));
        let boost = f64::from(self.boost);
        single(match self.formula {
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
            Formula::Dirichlet { mu } => dirichlet(mu, counts, (freq, length), boost),
            Formula::JelinekMercer { lambda } => {
                boost * jelinek_mercer(lambda, counts, freq, length)
            }
            Formula::Bm25 { .. } | Formula::LegacyBm25 { .. } | Formula::Boost => boost,
        })
    }

    pub(super) fn parts(&self) -> (Formula, &[Counts], f32) {
        (self.formula, &self.counts, self.boost)
    }
}

/// Java's `(float)`.
pub(super) fn single(value: f64) -> f32 {
    value.as_()
}
