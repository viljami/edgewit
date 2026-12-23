//! The words of a field that are spelled much like another one: Lucene's `DirectSpellChecker`.
//! <https://github.com/apache/lucene/blob/releases/lucene/10.6.0/lucene/suggest/src/java/org/apache/lucene/search/spell/DirectSpellChecker.java>

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

use num_traits::AsPrimitive;

use super::{distance::Distance, options, words::Words};
use crate::{error::IndexError, json_tree::Field, search::fuzzy::terms::Rule};

/// Which words get others: `suggest_mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Those the field does not have.
    Missing,
    /// All, if the others are in more documents.
    Popular,
    Always,
}

/// Which of two words comes first: `sort`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Score,
    Frequency,
}

impl Order {
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for another name.
    pub fn parse(name: &str) -> Result<Self, IndexError> {
        match name.to_uppercase().as_str() {
            "SCORE" => Ok(Self::Score),
            "FREQUENCY" => Ok(Self::Frequency),
            other => Err(no_constant("SortBy", other)),
        }
    }

    /// Whether the word `a` comes before `b`, each with its score and in how many documents it is.
    pub fn compare(self, a: (&str, f32, u64), b: (&str, f32, u64)) -> Ordering {
        let by_score = b.1.total_cmp(&a.1);
        let by_frequency = b.2.cmp(&a.2);
        let first = match self {
            Self::Score => by_score.then(by_frequency),
            Self::Frequency => by_frequency.then(by_score),
        };
        first.then_with(|| a.0.cmp(b.0))
    }
}

/// Java's error for a name that an enum of OpenSearch's suggesters does not have.
pub fn no_constant(of: &str, name: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "No enum constant org.opensearch.search.suggest.{of}.{name}"
    ))
}

/// What a word near another one must be.
#[derive(Debug, Clone, PartialEq)]
pub struct Spelling {
    pub mode: Mode,
    pub order: Order,
    pub distance: Distance,
    /// The lowest score.
    pub accuracy: f32,
    pub max_edits: usize,
    /// How many times as many words as asked for are looked at.
    pub max_inspections: usize,
    /// A word in more documents than this is right as it is: a number of them, or below 1 a share.
    pub max_term_freq: f32,
    /// The letters at the start that are the same.
    pub prefix_length: usize,
    /// How long a word is that gets others.
    pub min_word_length: usize,
    /// In how many documents a word must be, or below 1 in what share.
    pub min_doc_freq: f32,
}

impl Default for Spelling {
    fn default() -> Self {
        Self {
            mode: Mode::Missing,
            order: Order::Score,
            distance: Distance::Edits,
            accuracy: 0.5,
            max_edits: 2,
            max_inspections: 5,
            max_term_freq: 0.01,
            prefix_length: 1,
            min_word_length: 4,
            min_doc_freq: 0.0,
        }
    }
}

/// A word near another one.
#[derive(Debug, Clone, PartialEq)]
pub struct Near {
    pub text: String,
    pub score: f32,
    /// In how many documents it is.
    pub documents: u64,
}

impl Near {
    fn place(&self) -> (&str, f32, u64) {
        (&self.text, self.score, self.documents)
    }
}

impl Eq for Near {}

impl PartialOrd for Near {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The best word last: the one with the highest score, then the first in the alphabet.
impl Ord for Near {
    fn cmp(&self, other: &Self) -> Ordering {
        let by_score = self.score.total_cmp(&other.score);
        by_score.then_with(|| other.text.cmp(&self.text))
    }
}

/// What to look for: words in more than `above` documents, the best `count` of them.
#[derive(Clone, Copy)]
struct Wanted<'w> {
    word: &'w str,
    above: u64,
    count: usize,
}

impl Spelling {
    /// Reads `field` when it is one of the options of a `term` suggester.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a value out of range.
    pub fn read(&mut self, field: &Field) -> Result<bool, IndexError> {
        let refuse = |reason: &str| Err(IndexError::illegal_argument(reason));
        match field.name.as_str() {
            "suggest_mode" => {
                self.mode = match options::text(&field.value).to_uppercase().as_str() {
                    "MISSING" => Mode::Missing,
                    "POPULAR" => Mode::Popular,
                    "ALWAYS" => Mode::Always,
                    other => {
                        return Err(no_constant("term.TermSuggestionBuilder.SuggestMode", other));
                    }
                }
            }
            "sort" => self.order = Order::parse(&options::text(&field.value))?,
            "string_distance" => {
                let name = options::text(&field.value);
                self.distance = Distance::parse(&name, &name)?;
            }
            "accuracy" => {
                self.accuracy = options::float(field)?;
                if !(0.0..=1.0).contains(&self.accuracy) {
                    return refuse("accuracy must be between 0 and 1");
                }
            }
            "max_edits" => match options::whole(field)? {
                1 => self.max_edits = 1,
                2 => self.max_edits = 2,
                _ => return refuse("maxEdits must be between 1 and 2"),
            },
            "max_inspections" => {
                self.max_inspections = least(field, 0, "maxInspections must be positive")?;
            }
            "prefix_length" => {
                self.prefix_length = least(field, 0, "prefixLength must be positive")?;
            }
            "min_word_length" => {
                let reason = "minWordLength must be greater or equal to 1";
                self.min_word_length = least(field, 1, reason)?;
            }
            "max_term_freq" => self.max_term_freq = frequency(field, "maxTermFreq")?,
            "min_doc_freq" => self.min_doc_freq = frequency(field, "minDocFreq")?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The best `count` words of `words` that are spelled like `word`, in more than `min_doc_freq` documents or
    /// a share of them.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn near(
        &self,
        words: &Words<'_>,
        word: &str,
        count: usize,
        min_doc_freq: f32,
    ) -> Result<Vec<Near>, IndexError> {
        if word.chars().count() < self.min_word_length {
            return Ok(Vec::new());
        }
        let word = word.to_lowercase();
        let known = words.documents_with(&word)?;
        if self.mode == Mode::Missing && known > 0 {
            return Ok(Vec::new());
        }
        let documents: f32 = words.documents().as_();
        let most: u64 = if self.max_term_freq >= 1.0 {
            self.max_term_freq.as_()
        } else {
            (self.max_term_freq * documents).ceil().as_()
        };
        if known > most {
            return Ok(Vec::new());
        }
        let least: u64 = if min_doc_freq >= 1.0 {
            min_doc_freq.as_()
        } else {
            let share: u64 = (min_doc_freq * documents).as_();
            share.saturating_sub(1)
        };
        let popular = if self.mode == Mode::Popular { known } else { 0 };
        let wanted = Wanted {
            word: &word,
            above: popular.max(least),
            count: count.saturating_mul(self.max_inspections),
        };
        let mut found = self.within(1, words, wanted)?;
        if self.max_edits > 1 && found.len() < wanted.count {
            found.append(&mut self.within(self.max_edits, words, wanted)?);
        }
        let mut found: Vec<Near> = found.into_values().collect();
        found.sort_by(|a, b| self.order.compare(a.place(), b.place()));
        found.truncate(count);
        Ok(found)
    }

    /// The best words at most `edits` edits away, by their text.
    fn within(
        &self,
        edits: usize,
        words: &Words<'_>,
        wanted: Wanted<'_>,
    ) -> Result<BTreeMap<String, Near>, IndexError> {
        let rule = Rule {
            max_edits: edits,
            prefix_length: self.prefix_length.max(edits - 1),
            transpositions: true,
        };
        let mut best: BTreeSet<Near> = BTreeSet::new();
        for near in words.near(wanted.word, rule)? {
            let full = best.len() >= wanted.count;
            if full && best.first().is_none_or(|worst| near.boost <= worst.score) {
                continue;
            }
            if near.text == wanted.word {
                continue;
            }
            let documents = words.documents_with(&near.text)?;
            if documents <= wanted.above {
                continue;
            }
            let score = self.distance.between(wanted.word, &near.text);
            let score = score.unwrap_or(near.boost);
            if score < self.accuracy {
                continue;
            }
            best.insert(Near {
                text: near.text,
                score,
                documents,
            });
            if best.len() > wanted.count {
                best.pop_first();
            }
        }
        let by_text = |near: Near| (near.text.clone(), near);
        Ok(best.into_iter().map(by_text).collect())
    }
}

/// A whole number of at least `least`, or the error `reason`.
fn least(field: &Field, least: usize, reason: &str) -> Result<usize, IndexError> {
    let number = usize::try_from(options::whole(field)?).ok();
    let refused = || IndexError::illegal_argument(reason);
    number.filter(|number| *number >= least).ok_or_else(refused)
}

/// A number of documents, or a share of them up to 1. OpenSearch calls the option `name`.
fn frequency(field: &Field, name: &str) -> Result<f32, IndexError> {
    let value = options::float(field)?;
    if value < 0.0 {
        return Err(IndexError::illegal_argument(format!(
            "{name} must be positive"
        )));
    }
    if value > 1.0 && value.fract() != 0.0 {
        return Err(IndexError::illegal_argument(format!(
            "if {name} is greater than 1, it must not be a fraction"
        )));
    }
    Ok(value)
}
