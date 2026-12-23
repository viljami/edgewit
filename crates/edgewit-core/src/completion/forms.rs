//! The words of a text on one line, as Lucene's `ConcatenateGraphFilter` puts them: once for each way through them, when
//! some words stand for others.

use std::collections::{BTreeMap, BTreeSet};

use crate::analysis::{Analyzer, Token};

/// Stands between two words.
pub const BETWEEN: char = '\u{1f}';
/// OpenSearch's place of a word that is left out.
pub const HOLE: char = '\u{1e}';
/// The most ways through a text that are kept.
const MOST: usize = 1000;

/// How words are put on a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reads {
    /// Whether words are kept apart.
    pub separators: bool,
    /// Whether a word that the analyzer leaves out leaves its place.
    pub gaps: bool,
}

/// The words of `text` on one line, for each way through them; none without words.
#[must_use]
pub fn forms(analyzer: &Analyzer, reads: Reads, text: &str) -> Vec<String> {
    let (mut tokens, end) = analyzer.analyze_to_end(text);
    let Some(last) = tokens.last().map(|token| token.position) else {
        return Vec::new();
    };
    let mut after = end.saturating_sub(last + 1);
    if !reads.gaps {
        close(&mut tokens);
        after = 0;
    }
    let ways = Ways::of(&tokens, reads.separators, after);
    let mut found = BTreeSet::new();
    ways.from(0, String::new(), &mut found);
    found.into_iter().collect()
}

/// Moves the tokens to the first positions that keep them in order.
fn close(tokens: &mut [Token]) {
    let (mut before, mut place) = (None, 0);
    for token in tokens {
        if before.is_some_and(|before| before != token.position) {
            place += 1;
        }
        before = Some(token.position);
        token.position = place;
    }
}

struct Ways<'a> {
    words: BTreeMap<u32, Vec<&'a Token>>,
    /// The positions that a word ends before.
    reached: BTreeSet<u32>,
    last: u32,
    between: &'static str,
    /// How many places are left out after the last word.
    after: u32,
}

impl<'a> Ways<'a> {
    fn of(tokens: &'a [Token], separators: bool, after: u32) -> Self {
        let mut words: BTreeMap<u32, Vec<&Token>> = BTreeMap::new();
        for token in tokens {
            words.entry(token.position).or_default().push(token);
        }
        Self {
            reached: tokens.iter().map(end_of).collect(),
            last: words.keys().next_back().copied().unwrap_or(0),
            words,
            between: if separators { "\u{1f}" } else { "" },
            after,
        }
    }

    /// Adds each way from the position `at` to the end, after the words `before`.
    fn from(&self, at: u32, before: String, found: &mut BTreeSet<String>) {
        if found.len() >= MOST {
            return;
        }
        let words = self.words.get(&at);
        for word in words.into_iter().flatten() {
            if word.text.is_empty() {
                continue;
            }
            let mut line = format!("{before}{}", word.text);
            let next = end_of(word);
            if next > self.last {
                (0..self.after).for_each(|_| line.push_str(self.between));
                found.insert(line);
            } else {
                self.from(next, line + self.between, found);
            }
        }
        let next = at + 1;
        if next <= self.last && (words.is_none() || !self.reached.contains(&next)) {
            self.from(next, before + self.between, found);
        }
    }
}

fn end_of(token: &Token) -> u32 {
    token.position + token.length.max(1)
}
