//! The `phrase` suggester: a whole text with its unlikely words changed. Each word may be one of its candidates
//! ([`candidates`]), and the texts with the likeliest words after each other win ([`likelihood`], [`corrections`]).
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/did-you-mean/#phrase-suggester>

mod candidates;
mod collate;
mod corrections;
mod generator;
mod likelihood;
mod parse;

pub use self::parse::parse;
use self::{
    candidates::{Slot, Source},
    collate::{Check, Collate},
    corrections::Search,
    generator::Generator,
    likelihood::{Likelihood, Smoothing},
};
use super::{
    Choice, Entry, units,
    words::{Reading, Words},
};
use crate::{
    analysis::{Token, filter::shingle::Singles},
    error::{ErrorKind, IndexError},
    search::compile::Context,
};

/// The options of a `phrase` suggester.
#[derive(Debug, Clone, PartialEq)]
pub struct Phrase {
    separator: String,
    /// How likely a word is right that the field has.
    likelihood: f64,
    /// How much likelier than the text itself a suggestion must be.
    confidence: f64,
    /// How many words may be wrong: a number, or below 1 a share of them.
    max_errors: f32,
    /// How many words after each other count; without it, as many as the field's analyzer joins.
    gram_size: Option<usize>,
    /// Whether joined words are left out of the text's words.
    single_words: bool,
    /// A text of this many words or more gets no suggestion.
    token_limit: usize,
    /// What goes around changed words.
    tags: Option<(String, String)>,
    smoothing: Smoothing,
    generators: Vec<Generator>,
    collate: Collate,
}

/// The lowest cutoff: Java's `Double.MIN_VALUE`.
const LOWEST: f64 = f64::from_bits(1);

/// A phrase suggester on one shard.
pub struct Ready<'a> {
    phrase: &'a Phrase,
    reading: &'a Reading<'a>,
    /// The words of the field, and where candidates come from; `None` when either has no words.
    from: Option<(Words<'a>, Vec<Source<'a>>)>,
    gram_size: usize,
    check: Option<Check<'a>>,
}

impl Phrase {
    /// This suggester for the words of the field at `path`, for a text that `reading` splits.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a generator that cannot work.
    pub fn on<'a>(
        &'a self,
        ctx: &'a Context<'a>,
        path: &'a str,
        reading: &'a Reading<'a>,
    ) -> Result<Ready<'a>, IndexError> {
        let mut sources = Vec::new();
        for generator in &self.generators {
            sources.extend(Source::of(ctx, generator, self.likelihood)?);
        }
        let joins = reading.shingles();
        if self.generators.is_empty() {
            if self.single_words && joins.is_some_and(|joins| joins.words != Singles::All) {
                return Err(IndexError::illegal_argument(format!(
                    "The default candidate generator for phrase suggest can't operate on field: [{path}] since it \
                     doesn't emit unigrams. If this is intentional try to set the candidate generator field explicitly"
                )));
            }
            sources.extend(Source::of_field(ctx, path, self.likelihood)?);
        }
        let words = Words::of(ctx, path)?.filter(|_| !sources.is_empty());
        let check = match &words {
            Some(_) => self.collate.on(ctx)?,
            None => None,
        };
        Ok(Ready {
            check,
            phrase: self,
            reading,
            from: words.map(|words| (words, sources)),
            gram_size: self
                .gram_size
                .unwrap_or_else(|| joins.map_or(1, |joins| joins.max)),
        })
    }

    /// The words of a text that may be wrong, from its `tokens`.
    fn slots(&self, sources: &[Source<'_>], tokens: &[Token]) -> Result<Vec<Slot>, IndexError> {
        let Some(first) = sources.first() else {
            return Ok(Vec::new());
        };
        let mut slots: Vec<Slot> = Vec::new();
        let (mut before, mut single) = (None, false);
        for token in tokens {
            let beside = before.replace(token.position) == Some(token.position);
            if self.single_words && token.kind == "shingle" {
                continue;
            }
            single = true;
            match slots.last_mut() {
                Some(slot) if beside && token.kind == "SYNONYM" => {
                    slot.candidates
                        .extend(first.known(&token.text, self.likelihood)?);
                }
                _ => slots.push(Slot::new(first.given(&token.text)?)),
            }
        }
        if !single && !tokens.is_empty() {
            return Err(IndexError::of(
                ErrorKind::IllegalStateException,
                "At least one unigram is required but all tokens were ngrams",
            ));
        }
        Ok(slots)
    }
}

impl Ready<'_> {
    /// The entry of `text`, with at most `count` other texts.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_state_exception` for a text that is only joined words, and any tantivy failure.
    pub fn entry(&mut self, text: &str, count: usize) -> Result<Entry, IndexError> {
        let mut entry = Entry {
            text: text.to_owned(),
            offset: 0,
            length: units(text),
            cutoff: LOWEST,
            choices: Vec::new(),
        };
        let Some((words, sources)) = &self.from else {
            return Ok(entry);
        };
        let phrase = self.phrase;
        let mut slots = phrase.slots(sources, &self.reading.words(text)?)?;
        if slots.is_empty() || slots.len() >= phrase.token_limit {
            return Ok(entry);
        }
        for slot in &mut slots {
            for source in sources {
                source.add(slot)?;
            }
            slot.keep(count);
        }
        let likelihood = Likelihood::new(phrase, words, self.gram_size)?;
        let search = Search::new(&likelihood, &slots, count);
        if phrase.confidence > 0.0 {
            entry.cutoff = search.score_of_the_text()? * phrase.confidence;
        }
        for found in search.best(entry.cutoff, phrase.max_errors)? {
            let text = found.text(None);
            let finds = match &mut self.check {
                Some(check) => Some(check.finds(&text)?),
                None => None,
            };
            if finds == Some(false) && !phrase.collate.prune {
                continue;
            }
            let choice = Choice {
                text,
                score: found.shown_score(),
                freq: finds.filter(|_| phrase.collate.prune).map(u64::from),
                highlighted: phrase.tags.as_ref().map(|tags| found.text(Some(tags))),
            };
            if f64::from(choice.score) > entry.cutoff {
                entry.choices.push(choice);
            }
        }
        Ok(entry)
    }
}
