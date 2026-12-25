//! `hunspell`: the stems that a word has in a dictionary (Lucene's `HunspellStemFilter`).

use std::sync::Arc;

use edgewit_hunspell::Dictionary;

use super::growth::Size;
use crate::{
    analysis::{
        dictionaries::Source,
        params::Params,
        token::{Token, Tokens},
    },
    error::IndexError,
};

/// The most stems of one word. In 900,000 words of 15 languages none had more than 6.
const MOST_STEMS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunspell {
    /// None when files count as empty.
    dictionary: Option<Arc<Dictionary>>,
    /// `dedup`: each stem of a word once.
    once: bool,
    longest_only: bool,
    updateable: bool,
}

impl Hunspell {
    /// The filter that `params` define.
    ///
    /// # Errors
    ///
    /// Those of [`Source::define`], [`Source::read`] and [`Params::flag`].
    pub fn define(params: &Params) -> Result<Self, IndexError> {
        let updateable = params.flag("updateable", false)?;
        let source = Source::define(params)?;
        Ok(Self {
            dictionary: if params.without_files {
                None
            } else {
                Some(source.read()?)
            },
            once: params.flag("dedup", true)?,
            longest_only: params.flag("longest_only", false)?,
            updateable,
        })
    }

    #[must_use]
    pub fn is_updateable(&self) -> bool {
        self.updateable
    }

    /// The most that the filter makes of `tokens`.
    #[must_use]
    pub fn most(&self, tokens: Size) -> Size {
        let dictionary = self.dictionary.as_ref();
        let longest = dictionary.map_or(0, |dictionary| dictionary.longest_stem());
        let count = tokens.count.saturating_mul(MOST_STEMS);
        Size {
            count,
            bytes: tokens.bytes.saturating_add(count.saturating_mul(longest)),
            longest: tokens.longest.max(longest),
        }
    }

    pub fn apply(&self, tokens: &mut Tokens<'_>) {
        let Some(dictionary) = &self.dictionary else {
            return;
        };
        for token in std::mem::take(&mut tokens.list) {
            if tokens.budget.is_spent() {
                break;
            }
            let stems = if token.keyword {
                Vec::new()
            } else {
                self.stems(dictionary, &token.text)
            };
            if stems.is_empty() {
                tokens.list.push(token);
                continue;
            }
            for text in stems {
                if !tokens.budget.spend(text.len()) {
                    break;
                }
                tokens.list.push(Token {
                    text,
                    ..token.clone()
                });
            }
        }
    }

    fn stems(&self, dictionary: &Dictionary, word: &str) -> Vec<String> {
        let mut stems = dictionary.stems(word, self.once);
        if self.longest_only {
            let longest = stems.into_iter().max_by_key(|stem| {
                let units: Vec<u16> = stem.encode_utf16().collect();
                (units.len(), units)
            });
            return longest.into_iter().collect();
        }
        stems.truncate(MOST_STEMS);
        stems
    }
}
