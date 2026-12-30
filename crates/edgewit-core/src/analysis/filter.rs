//! Lucene's token filters as OpenSearch names them, and those that only the language analyzers use. A removed token leaves
//! a gap in the positions, as Lucene's position increments do.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/index/>

use std::collections::BTreeMap;

use super::{budget::Budget, refusal::Refusal, stemmer::Stemmer, token::Tokens};
use crate::java_regex::{JavaRegex, Replacement};
use condition::Condition;
use delimited::{Delimited, Encoding, Meaning};
use grams::Grams;
use normalization::Normalization;
use parts::Parts;
use predicate::Predicate;
use shingle::Shingles;
use synonyms::Synonyms;
pub use synonyms::rule;
use words::Words;

pub(crate) mod cjk;
mod compound;
mod concatenate;
mod condition;
pub mod define;
pub mod defined;
mod delimited;
mod flatten;
pub mod grams;
pub mod growth;
mod hunspell;
pub mod letters;
mod min_hash;
mod multiplexer;
pub mod normalization;
pub mod parts;
mod predicate;
mod several;
pub mod shingle;
mod synonyms;
mod thai;
mod whole;
pub mod words;

/// Lucene's `EnglishAnalyzer.ENGLISH_STOP_WORDS_SET`, the `stop` filter's default (`_english_`).
pub const ENGLISH_STOP_WORDS: [&str; 33] = [
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "for", "if", "in", "into", "is", "it",
    "no", "not", "of", "on", "or", "such", "that", "the", "their", "then", "there", "these",
    "they", "this", "to", "was", "will", "with",
];

/// The one reading of a delimited text that never fails.
const IDENTITY: Meaning = Meaning::Payload(Encoding::Identity);

/// What `lowercase` does with the letters of some languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lowercase {
    Any,
    Greek,
    Irish,
    Turkish,
}

/// A token filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    Lowercase(Lowercase),
    Uppercase,
    /// Removes these tokens.
    Stop(Words),
    /// Removes the tokens that are not among these.
    Keep(Words),
    /// Keeps the tokens of these types, or with `exclude` those of other types.
    KeepTypes {
        types: Vec<String>,
        exclude: bool,
    },
    /// Keeps the tokens of `min` to `max` UTF-16 units.
    Length {
        min: usize,
        max: usize,
    },
    Limit {
        max: usize,
        all: bool,
    },
    Unique {
        same_position: bool,
    },
    Fingerprint {
        separator: char,
        max: usize,
    },
    /// Cuts a token after `length` UTF-16 units, and also a pattern when an index defines the filter.
    Truncate {
        length: usize,
        patterns: bool,
    },
    Trim,
    Reverse,
    Replace {
        pattern: JavaRegex,
        with: Replacement,
        all: bool,
    },
    /// Lucene's `ClassicFilter`: takes the `'s` off what the `classic` tokenizer calls an apostrophe word, and the dots
    /// off its acronyms. No tokenizer here has those types.
    Classic,
    AsciiFolding,
    /// `asciifolding` that keeps the word as it was too.
    Folded,
    ScandinavianFolding,
    /// Lucene's `EnglishPossessiveFilter`: takes the `'s` off the end of a token.
    EnglishPossessive,
    /// Lucene's `ElisionFilter`: takes one of these articles and the apostrophe after it off the start of a token.
    Elision(Words),
    /// Lucene's `ApostropheFilter`: cuts a token at its first apostrophe.
    Apostrophe,
    /// Lucene's `CJKWidthFilter` and `CJKBigramFilter`: see [`cjk`].
    CjkWidth,
    CjkBigram(cjk::Bigrams),
    Compound(compound::Compound),
    Concatenate(concatenate::Concatenate),
    Normalize(Normalization),
    /// Marks these words, which no stemmer changes then.
    Mark(Words),
    /// Marks the words that match.
    MarkPattern(JavaRegex),
    /// Gives these words a stem, and marks them.
    Overrides(BTreeMap<String, String>),
    Stem(Stemmer),
    /// Marks the words in `kept`, and stems the others.
    StemOthers {
        stemmer: Stemmer,
        kept: Words,
    },
    Grams(Grams),
    Shingles(Shingles),
    /// `keyword_repeat`.
    Repeat,
    /// Lucene's `ThaiRepeatFilter`: see [`thai`].
    RepeatThai,
    /// `remove_duplicates`.
    Once,
    /// `pattern_capture`.
    Captures {
        patterns: Vec<JavaRegex>,
        original: bool,
    },
    /// `common_grams`.
    Common {
        words: Words,
        query: bool,
    },
    /// `word_delimiter`.
    Parts(Box<Parts>),
    /// `word_delimiter_graph`.
    PartsGraph(Box<Parts>),
    /// `min_hash`: see [`min_hash`].
    MinHash(min_hash::MinHash),
    /// `hunspell`: see [`hunspell`].
    Hunspell(hunspell::Hunspell),
    Synonyms(Box<Synonyms>),
    /// `flatten_graph`.
    Flatten,
    /// `delimited_payload` and `delimited_term_freq`.
    Delimited(Delimited),
    /// `type_as_payload`: the type of a token as the bytes that an index keeps with it.
    TypeAsPayload,
    /// `multiplexer`: what each of the chains makes of a word.
    Several(Vec<Vec<Filter>>),
    /// `predicate_token_filter`: keeps the tokens that a script takes.
    Chosen(Predicate),
    /// `condition`: filters for the tokens that a script takes.
    Condition(Box<Condition>),
}

impl Filter {
    /// Changes `tokens` as this filter does.
    pub fn apply(&self, tokens: &mut Tokens<'_>) {
        match self {
            Self::Stop(words) => tokens.retain(|token| !words.contains(&token.text)),
            Self::Keep(words) => tokens.retain(|token| words.contains(&token.text)),
            Self::KeepTypes { types, exclude } => {
                tokens.retain(|token| types.iter().any(|kind| kind == token.kind) != *exclude);
            }
            Self::Length { min, max } => {
                tokens.retain(|token| (*min..=*max).contains(&token.text.encode_utf16().count()));
            }
            Self::Limit { max, all } => whole::limit(tokens, *max, *all),
            Self::Unique { same_position } => whole::unique(tokens, *same_position),
            Self::Fingerprint { separator, max } => whole::fingerprint(tokens, *separator, *max),
            Self::CjkBigram(bigrams) => cjk::pairs(tokens, bigrams),
            Self::Compound(compound) => compound.apply(tokens),
            Self::Concatenate(concatenate) => concatenate.apply(tokens),
            Self::Mark(words) => mark(tokens, words),
            Self::MarkPattern(pattern) => {
                for token in &mut tokens.list {
                    token.keyword |= pattern.matches(&token.text);
                }
            }
            Self::Overrides(stems) => {
                for token in tokens.list.iter_mut().filter(|token| !token.keyword) {
                    if let Some(stem) = stems.get(&token.text) {
                        token.text.clone_from(stem);
                        token.keyword = true;
                    }
                }
            }
            Self::Replace { pattern, with, all } => {
                for token in &mut tokens.list {
                    token.text = pattern.replace(&token.text, with, *all, &mut tokens.budget);
                    if tokens.budget.is_spent() {
                        break;
                    }
                }
            }
            Self::Stem(stemmer) => stem(tokens, *stemmer),
            Self::StemOthers { stemmer, kept } => {
                mark(tokens, kept);
                stem(tokens, *stemmer);
            }
            Self::Folded => several::folded(tokens),
            Self::Grams(grams) => grams.apply(tokens),
            Self::Shingles(shingles) => shingles.apply(tokens),
            Self::Repeat => several::twice(tokens),
            Self::RepeatThai => thai::repeated(tokens),
            Self::Once => several::once(tokens),
            Self::Captures { patterns, original } => {
                several::captures(tokens, patterns, *original);
            }
            Self::Common { words, query } => {
                several::common(tokens, words);
                if *query {
                    several::common_for_query(tokens);
                }
            }
            Self::Parts(parts) => parts::plain::apply(tokens, parts),
            Self::PartsGraph(parts) => parts::graph::apply(tokens, parts),
            Self::MinHash(hashes) => hashes.apply(tokens),
            Self::Hunspell(hunspell) => hunspell.apply(tokens),
            Self::Synonyms(synonyms) => synonyms.apply(tokens),
            Self::Flatten => flatten::apply(tokens),
            Self::Delimited(delimited) => delimited.apply(tokens),
            Self::TypeAsPayload => {
                for token in &mut tokens.list {
                    token.payload = Some(token.kind.as_bytes().into());
                }
            }
            Self::Several(chains) => multiplexer::apply(tokens, chains),
            Self::Chosen(predicate) => predicate.keep(tokens),
            Self::Condition(condition) => condition.apply(tokens),
            _ => tokens.change(|word| self.change(word)),
        }
    }

    /// The text this filter makes of `word`; the same, for a filter that does more than change letters.
    #[must_use]
    pub fn change(&self, word: &str) -> String {
        match self {
            Self::Lowercase(Lowercase::Any) => letters::lowercase(word),
            Self::Lowercase(Lowercase::Greek) => {
                word.chars().map(letters::greek_lowercase).collect()
            }
            Self::Lowercase(Lowercase::Irish) => letters::irish_lowercase(word),
            Self::Lowercase(Lowercase::Turkish) => letters::turkish_lowercase(word),
            Self::Uppercase => letters::uppercase(word),
            Self::Truncate { length, .. } => letters::truncate(word, *length),
            Self::Trim => word.trim_matches(|c| c <= ' ').to_owned(),
            Self::Reverse => word.chars().rev().collect(),
            Self::Replace { pattern, with, all } => {
                pattern.replace(word, with, *all, &mut Budget::default())
            }
            Self::AsciiFolding | Self::Folded => letters::ascii(word),
            Self::ScandinavianFolding => letters::scandinavian_folding(word),
            Self::EnglishPossessive => without_possessive(word),
            Self::Elision(articles) => without_article(word, articles),
            Self::Apostrophe => word
                .split(['\'', '\u{2019}'])
                .next()
                .unwrap_or(word)
                .to_owned(),
            Self::CjkWidth => cjk::usual_width(word),
            Self::Normalize(normalization) => normalization.normalize(word),
            _ => word.to_owned(),
        }
    }

    /// The filter as it reads the rules of a synonym filter after it; `None` when it leaves them alone.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`, with the filter's `name`, for one that makes more words of one.
    pub fn for_synonyms(&self, name: &str) -> Result<Option<Self>, Refusal> {
        match self {
            Self::Folded => Ok(Some(Self::AsciiFolding)),
            Self::Synonyms(synonyms) if !synonyms.is_graph() => Ok(None),
            Self::Compound(_) => Ok(None),
            Self::CjkBigram(bigrams) if !bigrams.stacks() => Ok(Some(self.clone())),
            Self::Fingerprint { .. }
            | Self::Grams(_)
            | Self::Shingles(_)
            | Self::Repeat
            | Self::Common { .. }
            | Self::Parts(_)
            | Self::PartsGraph(_)
            | Self::CjkBigram(_)
            | Self::Several(_) => Err(Refusal::on_use(format!(
                "Token filter [{name}] cannot be used to parse synonyms"
            ))),
            _ => Ok(Some(self.clone())),
        }
    }

    /// Whether it has rules that can change, so that only searches can use it.
    #[must_use]
    pub fn is_updateable(&self) -> bool {
        match self {
            Self::Synonyms(synonyms) => synonyms.is_updateable(),
            Self::Hunspell(hunspell) => hunspell.is_updateable(),
            _ => self.within().any(Self::is_updateable),
        }
    }

    /// Whether the filter can put two tokens at one position, or have one span several.
    #[must_use]
    pub fn stacks(&self) -> bool {
        if let Self::CjkBigram(bigrams) = self {
            return bigrams.stacks();
        }
        if let Self::Condition(condition) = self {
            return condition.filters.iter().any(Self::stacks);
        }
        matches!(
            self,
            Self::Folded
                | Self::Grams(_)
                | Self::Shingles(_)
                | Self::Repeat
                | Self::Captures { .. }
                | Self::Common { .. }
                | Self::Compound(_)
                | Self::Concatenate(_)
                | Self::Parts(_)
                | Self::PartsGraph(_)
                | Self::MinHash(_)
                | Self::Hunspell(_)
                | Self::Synonyms(_)
                | Self::Several(_)
        )
    }

    /// Whether OpenSearch also applies the filter to a pattern, such as `query_string`'s `Wor*`, and lets a normalizer
    /// have it.
    #[must_use]
    pub fn normalizes(&self) -> bool {
        match self {
            Self::Truncate { patterns, .. } => *patterns,
            Self::Lowercase(_)
            | Self::Uppercase
            | Self::Trim
            | Self::AsciiFolding
            | Self::Folded
            | Self::ScandinavianFolding
            | Self::Elision(_)
            | Self::CjkWidth
            | Self::Normalize(_)
            | Self::Stem(Stemmer::Persian) => true,
            _ => false,
        }
    }

    /// How many filters it is, with those in it.
    #[must_use]
    pub fn count(&self) -> usize {
        self.within().map(Self::count).sum::<usize>() + 1
    }

    /// Whether the filter, or one in it, is one that `is`.
    fn has(&self, is: &impl Fn(&Self) -> bool) -> bool {
        is(self) || self.within().any(|filter| filter.has(is))
    }

    /// The filters in it.
    fn within(&self) -> impl Iterator<Item = &Self> {
        let (chains, filters) = match self {
            Self::Several(chains) => (chains.as_slice(), [].as_slice()),
            Self::Condition(condition) => ([].as_slice(), condition.filters.as_slice()),
            _ => ([].as_slice(), [].as_slice()),
        };
        chains.iter().flatten().chain(filters)
    }

    /// Whether the filter sets payloads, which `_analyze` then shows.
    #[must_use]
    pub fn has_payloads(&self) -> bool {
        self.has(&|filter| match filter {
            Self::Delimited(delimited) => delimited.meaning() != Meaning::Frequency,
            _ => matches!(filter, Self::TypeAsPayload),
        })
    }

    /// Whether the filter sets how often a word counts.
    #[must_use]
    pub fn has_frequencies(&self) -> bool {
        self.has(&|filter| match filter {
            Self::Delimited(delimited) => delimited.meaning() == Meaning::Frequency,
            _ => matches!(filter, Self::Concatenate(_)),
        })
    }

    /// Whether there are texts that the filter refuses.
    #[must_use]
    pub fn refuses(&self) -> bool {
        self.has(&|filter| match filter {
            Self::Delimited(delimited) => delimited.meaning() != IDENTITY,
            _ => matches!(
                filter,
                Self::Concatenate(_) | Self::Chosen(_) | Self::Condition(_)
            ),
        })
    }

    /// Whether the filter reads or sets Lucene's `KeywordAttribute`, which `_analyze` then shows.
    #[must_use]
    pub fn marks(&self) -> bool {
        if let Self::Several(_) = self {
            return self.within().any(Self::marks);
        }
        matches!(
            self,
            Self::Mark(_)
                | Self::MarkPattern(_)
                | Self::Overrides(_)
                | Self::Stem(_)
                | Self::StemOthers { .. }
                | Self::Hunspell(_)
                | Self::Truncate { .. }
                | Self::Repeat
                | Self::Parts(_)
                | Self::PartsGraph(_)
                | Self::Chosen(_)
                | Self::Condition(_)
                | Self::Normalize(
                    Normalization::Bengali | Normalization::Hindi | Normalization::Thai
                )
        )
    }
}

fn mark(tokens: &mut Tokens<'_>, words: &Words) {
    for token in &mut tokens.list {
        token.keyword |= words.contains(&token.text);
    }
}

fn stem(tokens: &mut Tokens<'_>, stemmer: Stemmer) {
    for token in tokens.list.iter_mut().filter(|token| !token.keyword) {
        token.text = stemmer.stem(&token.text);
    }
}

fn without_possessive(word: &str) -> String {
    word.strip_suffix(['s', 'S'])
        .and_then(|word| word.strip_suffix(['\'', '\u{2019}', '\u{FF07}']))
        .unwrap_or(word)
        .to_owned()
}

fn without_article(word: &str, articles: &Words) -> String {
    word.split_once(['\'', '\u{2019}'])
        .filter(|(article, _)| articles.contains(article))
        .map_or(word, |(_, rest)| rest)
        .to_owned()
}

#[cfg(test)]
mod tests;
