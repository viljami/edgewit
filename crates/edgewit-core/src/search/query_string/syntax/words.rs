//! Neighbouring bare words, which Lucene's parser reads as one text (its `MultiTerm` rule).

use super::{Node, Parser, term, unescape};

/// The characters that make of the word they start something else than a bare word.
const LEADING: &[char] = &['+', '-', '!', '>', '<'];

impl Parser {
    /// The bare words from here on, when there are at least two; else nothing is read. A word that an operator, a
    /// boost or a `~` follows is not one of them, nor is one with a wildcard or a field.
    pub(super) fn words(&mut self) -> Option<Node> {
        let start = self.at;
        let mut words = Vec::new();
        let mut end = start;
        while let Some(word) = self.bare_word() {
            words.push(word);
            end = self.at;
        }
        self.at = if words.len() > 1 { end } else { start };
        (words.len() > 1).then_some(Node::Words { words })
    }

    /// The next word, unescaped, if it may stand in a run of words.
    fn bare_word(&mut self) -> Option<String> {
        self.skip_spaces();
        if self.peek().is_some_and(|c| LEADING.contains(&c)) || self.joins() || self.keyword("NOT")
        {
            return None;
        }
        let raw = self.word();
        if raw.is_empty()
            || !matches!(term(None, &raw), Node::Term { .. })
            || matches!(self.peek(), Some(':' | '^' | '~'))
        {
            return None;
        }
        let end = self.at;
        self.skip_spaces();
        let alone = self.joins() || self.word() == "*";
        self.at = end;
        (!alone).then(|| unescape(&raw))
    }

    /// Whether an `AND` or an `OR` comes next.
    fn joins(&self) -> bool {
        let next = |text: &str| {
            let rest = self.chars.get(self.at..).unwrap_or_default();
            rest.iter().take(2).copied().eq(text.chars())
        };
        self.keyword("AND") || self.keyword("OR") || next("&&") || next("||")
    }
}
