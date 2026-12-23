//! What an analyzer turns text into.

use super::budget::Budget;

/// One token: its text, its position (0-based, counted per analyzed text), its byte offsets in the text, and its
/// Lucene type, such as `<ALPHANUM>` or `word`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    pub position: u32,
    pub start: usize,
    pub end: usize,
    pub kind: &'static str,
    /// Lucene's `KeywordAttribute`: stemmers leave the token as it is.
    pub keyword: bool,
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
    /// What the tokens may still grow by.
    pub budget: Budget,
}

impl Tokens<'_> {
    /// Keeps the tokens that pass `keep`; the others leave a gap in the positions.
    pub fn retain(&mut self, mut keep: impl FnMut(&Token) -> bool) {
        self.list.retain(|token| keep(token));
    }

    /// Changes the text of each token.
    pub fn change(&mut self, change: impl Fn(&str) -> String) {
        for token in &mut self.list {
            token.text = change(&token.text);
        }
    }
}
