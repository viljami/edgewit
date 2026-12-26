//! Which tokens of a field a query looks for, and which of the query's words each one is, as Lucene's
//! `UnifiedHighlighter` tells them apart to score passages with ([`super::passages`]).

use std::collections::{HashMap, HashSet};

use super::{
    marker::Token,
    terms::{Matcher, Word},
};

/// A token that is found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Found {
    /// Its place among the tokens.
    pub token: usize,
    /// Which of the words that the query looks for it is.
    pub term: usize,
    /// How often that one is in the field.
    pub count: i32,
}

/// What a query looks for in a field.
pub(super) struct Sought<'a> {
    exact: HashSet<&'a str>,
    /// Those that are no single word, with the fields they are looked for in: Lucene counts one pattern for two fields
    /// twice. They have the numbers from 0, and single words those after them.
    patterns: Vec<(&'a str, &'a Word)>,
    /// What looks for several words beside each other.
    together: Vec<&'a Matcher>,
    numbers: HashMap<String, usize>,
}

impl<'a> Sought<'a> {
    pub fn by(matchers: &[&'a Matcher]) -> Self {
        let mut exact: HashSet<&str> = HashSet::new();
        let mut patterns: Vec<(&str, &Word)> = Vec::new();
        let mut together = Vec::new();
        for &matcher in matchers {
            let Some(word) = matcher.word() else {
                together.push(matcher);
                continue;
            };
            word.each(&mut |word| match word {
                Word::Exact(text) => {
                    exact.insert(text);
                }
                _ if patterns.contains(&(&matcher.field, word)) => {}
                _ => patterns.push((&matcher.field, word)),
            });
        }
        Self {
            exact,
            patterns,
            together,
            numbers: HashMap::new(),
        }
    }

    /// Whether it has patterns, for which every word of a field is looked at.
    pub fn has_patterns(&self) -> bool {
        !self.patterns.is_empty()
    }

    /// Those that are among `tokens`. A token that several patterns find is there for each.
    pub fn among(&mut self, tokens: &[Token<'_>]) -> Vec<Found> {
        let mut near = vec![false; tokens.len()];
        for matcher in &self.together {
            matcher.places(tokens, &mut |place| {
                for &at in place.tokens {
                    near[at] = true;
                }
            });
        }
        let mut found = Vec::new();
        let mut counts: HashMap<usize, i32> = HashMap::new();
        for (at, (token, near)) in tokens.iter().zip(near).enumerate() {
            let text: &str = &token.text;
            let one = near || self.exact.contains(text);
            let one = one.then(|| self.number(text));
            let matching = self.patterns.iter().enumerate();
            let matching = matching.filter(|(_, (_, pattern))| pattern.is(text));
            for term in one.into_iter().chain(matching.map(|(pattern, _)| pattern)) {
                *counts.entry(term).or_default() += 1;
                found.push(Found {
                    token: at,
                    term,
                    count: 0,
                });
            }
        }
        for found in &mut found {
            found.count = counts[&found.term];
        }
        found
    }

    /// The number of a single word, the same in every field.
    fn number(&mut self, text: &str) -> usize {
        let next = self.patterns.len() + self.numbers.len();
        if let Some(number) = self.numbers.get(text) {
            return *number;
        }
        self.numbers.insert(text.to_owned(), next);
        next
    }
}
