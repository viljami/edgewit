//! The words that may stand for each word of a text: OpenSearch's `DirectCandidateGenerator` and
//! `MultiCandidateGeneratorWrapper`.
//! <https://github.com/opensearch-project/OpenSearch/tree/3.10.1/server/src/main/java/org/opensearch/search/suggest/phrase>

use std::{borrow::Cow, cmp::Ordering};

use num_traits::AsPrimitive;

use super::Generator;
use crate::{
    analysis::Analyzer,
    error::IndexError,
    search::{
        compile::Context,
        suggest::{
            spelling::{Mode, Spelling},
            words::{Words, analyzer},
        },
    },
};

/// A word that may stand in the text.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub text: String,
    /// In how many documents it is, and how often it is in them.
    pub documents: u64,
    pub count: u64,
    /// How much it is like the word of the text.
    pub alike: f64,
    /// How likely it is to stand here, whatever is before it.
    pub score: f64,
    /// Whether it is the word of the text.
    pub given: bool,
}

impl Candidate {
    /// The likelier candidate first, then the first in the alphabet.
    fn before(&self, other: &Self) -> Ordering {
        let by_score = other.score.total_cmp(&self.score);
        by_score.then_with(|| self.text.cmp(&other.text))
    }
}

/// A word of the text, and what may stand for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub given: Candidate,
    pub candidates: Vec<Candidate>,
}

impl Slot {
    pub fn new(given: Candidate) -> Self {
        Self {
            given,
            candidates: Vec::new(),
        }
    }

    /// Adds `found`, whose words take the place of the same ones that are here.
    fn add(&mut self, found: Vec<Candidate>) {
        let before = std::mem::take(&mut self.candidates);
        for candidate in found.into_iter().chain(before) {
            let has = self.candidates.iter().any(|has| has.text == candidate.text);
            if !has {
                self.candidates.push(candidate);
            }
        }
        self.candidates.sort_by(Candidate::before);
    }

    /// Keeps the likeliest `count` candidates.
    pub fn keep(&mut self, count: usize) {
        if self.candidates.len() > count {
            self.candidates.sort_by(Candidate::before);
            self.candidates.truncate(count);
        }
    }
}

/// A field that candidates come from, on one shard.
pub struct Source<'a> {
    words: Words<'a>,
    spelling: Spelling,
    size: usize,
    before: Option<Analyzer>,
    after: Option<Analyzer>,
    likelihood: f64,
}

impl<'a> Source<'a> {
    /// What `generator` gives candidates from; `None` when its field has no words.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for an option or an analyzer that it does not have.
    pub fn of(
        ctx: &Context<'a>,
        generator: &'a Generator,
        likelihood: f64,
    ) -> Result<Option<Self>, IndexError> {
        let named = |name: &Option<String>| {
            let name = name.as_deref();
            name.map(|name| analyzer(ctx, name, "Analyzer")).transpose()
        };
        let (before, after) = (
            named(&generator.pre_filter)?,
            named(&generator.post_filter)?,
        );
        let spelling = generator.spelling()?;
        Ok(Words::of(ctx, &generator.field)?.map(|words| Self {
            words,
            spelling,
            size: generator.size,
            before,
            after,
            likelihood,
        }))
    }

    /// Candidates from the field at `path` itself, for a suggester that names no generator.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn of_field(
        ctx: &Context<'a>,
        path: &'a str,
        likelihood: f64,
    ) -> Result<Option<Self>, IndexError> {
        let Generator { size, .. } = Generator::of_field(path);
        Ok(Words::of(ctx, path)?.map(|words| Self {
            words,
            spelling: Spelling::default(),
            size,
            before: None,
            after: None,
            likelihood,
        }))
    }

    /// `word`, which the text has.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn given(&self, word: &str) -> Result<Candidate, IndexError> {
        let mut given = self.candidate(word, 1.0)?;
        given.given = true;
        Ok(given)
    }

    /// `word`, another word for the one before it, when the field has it.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn known(&self, word: &str, alike: f64) -> Result<Option<Candidate>, IndexError> {
        let candidate = self.candidate(word, alike)?;
        Ok((candidate.documents > 0).then_some(candidate))
    }

    /// `word` with the counts that it has once it is read as the field's words are.
    fn candidate(&self, word: &str, alike: f64) -> Result<Candidate, IndexError> {
        let looked_up = self.look_up(word);
        let (documents, count) = self.counts(&looked_up)?;
        Ok(Candidate {
            text: word.to_owned(),
            documents,
            count,
            alike,
            score: self.score(count, alike),
            given: false,
        })
    }

    fn look_up<'w>(&self, word: &'w str) -> Cow<'w, str> {
        match &self.before {
            None => Cow::Borrowed(word),
            Some(analyzer) => {
                let last = analyzer.analyze(word).pop();
                Cow::Owned(last.map(|token| token.text).unwrap_or_default())
            }
        }
    }

    fn counts(&self, word: &str) -> Result<(u64, u64), IndexError> {
        let documents = self.words.documents_with(word)?;
        Ok((documents, self.words.count(word)?))
    }

    fn score(&self, count: u64, alike: f64) -> f64 {
        let (count, total): (f64, f64) = (count.as_(), self.words.total.as_());
        alike * ((count + 1.0) / (total + 1.0))
    }

    /// Adds this field's candidates to `slot`.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn add(&self, slot: &mut Slot) -> Result<(), IndexError> {
        let word = self.look_up(&slot.given.text);
        let mut least = self.spelling.min_doc_freq;
        if self.spelling.mode != Mode::Always {
            let likelier = self.likelier_than(slot.given.documents);
            if likelier >= f64::from(i32::MAX) {
                return Ok(());
            }
            least = least.max(likelier.as_());
        }
        let mut found = Vec::new();
        for near in self.spelling.near(&self.words, &word, self.size, least)? {
            let alike = f64::from(near.score);
            let (documents, count) = self.counts(&near.text)?;
            let candidate = Candidate {
                score: self.score(count, alike),
                text: near.text,
                documents,
                count,
                alike,
                given: false,
            };
            match &self.after {
                None => found.push(candidate),
                Some(analyzer) => found.extend(self.read_again(&candidate, analyzer)),
            }
        }
        slot.add(found);
        Ok(())
    }

    /// The words that `analyzer` makes of `candidate`, with its counts.
    fn read_again(&self, candidate: &Candidate, analyzer: &Analyzer) -> Vec<Candidate> {
        let mut before = None;
        let tokens = analyzer.analyze(&candidate.text).into_iter();
        tokens
            .map(|token| {
                let next = before.replace(token.position) != Some(token.position);
                let same = next && token.text == candidate.text;
                Candidate {
                    text: token.text,
                    alike: if same {
                        candidate.alike
                    } else {
                        self.likelihood
                    },
                    ..candidate.clone()
                }
            })
            .collect()
    }

    /// In how many documents a word must be to be likelier than one in `documents` of them.
    fn likelier_than(&self, documents: u64) -> f64 {
        if documents == 0 {
            return 0.0;
        }
        let least = self.spelling.min_doc_freq;
        let plateau = if least >= 1.0 {
            least.trunc()
        } else {
            let all: f32 = self.words.documents().as_();
            (all * least).trunc()
        };
        let documents: f64 = documents.as_();
        let above = (documents - f64::from(plateau)).log10() * (1.0 / 5.0_f64.log10());
        let more = (documents * above + 1.0 + 0.5).floor();
        // Not a number, when it is in fewer documents than any word must be, is none.
        more.clamp(0.0, f64::from(i32::MAX)).max(0.0)
    }
}
