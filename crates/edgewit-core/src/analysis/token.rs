//! What an analyzer turns text into.

use super::budget::Budget;
use crate::error::IndexError;

/// One token: its text, its position (0-based, counted per analyzed text), its byte offsets in the text, and its
/// Lucene type, such as `<ALPHANUM>` or `word`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    pub position: u32,
    pub start: usize,
    pub end: usize,
    pub kind: &'static str,
    /// How many positions it spans: more than one for a token that stands for several of another path.
    pub length: u32,
    /// Lucene's `KeywordAttribute`: stemmers leave the token as it is.
    pub keyword: bool,
    /// How often the index counts it.
    pub frequency: u32,
    /// The bytes that an index keeps with this place of the word.
    pub payload: Option<Box<[u8]>>,
}

/// One that a filter makes anew.
impl Default for Token {
    fn default() -> Self {
        Self {
            text: String::new(),
            position: 0,
            start: 0,
            end: 0,
            kind: "word",
            length: 1,
            keyword: false,
            frequency: 1,
            payload: None,
        }
    }
}

/// How far a tokenizer has read when it emits a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reads {
    /// To the end of the token.
    Token,
    /// The character after it too, which ends it.
    Delimiter,
    /// The whole text.
    All,
    /// The whole text and what the filters make of its end: `fingerprint` reads all tokens before it emits one.
    End,
}

/// A token and how many positions it is after the one before it, or after the start of the text: Lucene's position
/// increment.
pub type Step = (u32, Token);

/// The tokens of one text on their way through the filters.
#[derive(Debug, Clone)]
pub struct Tokens<'a> {
    /// The text as it was given, which the offsets of the tokens are in.
    pub text: &'a str,
    pub list: Vec<Token>,
    /// The first position after the text: a stop word at its end has one too.
    pub end: u32,
    /// The byte offset that the tokenizer read to.
    pub end_offset: usize,
    pub reads: Reads,
    /// Whether queries read the tokens by position only, whatever they span: Lucene's `DisableGraphAttribute`.
    pub flat: bool,
    /// What the tokens may still grow by.
    pub budget: Budget,
    /// Why a filter could not read the token after the last one.
    pub refused: Option<IndexError>,
    /// Whether a filter ended the text without a look at the tokens after the last one, as `limit` does.
    pub cut: bool,
}

impl Tokens<'_> {
    /// Keeps the tokens that pass `keep`; the others leave a gap in the positions.
    pub fn retain(&mut self, mut keep: impl FnMut(&Token) -> bool) {
        self.list.retain(|token| keep(token));
    }

    /// Takes out the tokens, and how many positions are after the last one.
    pub fn take(&mut self) -> (Vec<Step>, u32) {
        let mut next = 0;
        let steps = std::mem::take(&mut self.list)
            .into_iter()
            .map(|token| {
                let step = token.position + 1 - next;
                next = token.position + 1;
                (step, token)
            })
            .collect();
        // The first token can be at no position of its own.
        (steps, self.end.saturating_sub(next))
    }

    /// Puts tokens in the place of those that [`Tokens::take`] took out.
    pub fn put(&mut self, steps: Vec<Step>, after: u32) {
        let mut next = 0_u32;
        for (step, mut token) in steps {
            next += step;
            token.position = next.saturating_sub(1);
            self.list.push(token);
        }
        self.end = next + after;
    }

    /// Changes the text of each token.
    pub fn change(&mut self, change: impl Fn(&str) -> String) {
        for token in &mut self.list {
            token.text = change(&token.text);
        }
    }
}
