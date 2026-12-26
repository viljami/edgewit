//! The words of a phrase to mark: those that stand together as the phrase asks, found as Lucene's highlighter finds
//! them, with a span query (`SpanNearQuery`) in place of the phrase.

use super::{
    super::heap::Heap,
    marker::Token,
    terms::{Place, Word},
};

/// Words near each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phrase {
    pub words: Vec<Word>,
    /// The positions there may be between them.
    pub slop: usize,
    /// Whether they stand in this order.
    pub ordered: bool,
}

impl Phrase {
    /// Gives `take` every place in `tokens` that the phrase is at.
    pub fn places(&self, tokens: &[Token<'_>], take: &mut impl FnMut(Place<'_>)) {
        let places: Vec<Vec<usize>> = self
            .words
            .iter()
            .map(|word| matching(tokens, |token| word.is(token)))
            .collect();
        if places.iter().any(Vec::is_empty) {
            return;
        }
        if self.ordered {
            self.in_order(tokens, &places, take);
        } else {
            self.in_any_order(tokens, &places, take);
        }
    }

    /// From each place of the first word, the nearest place of each next one (`NearSpansOrdered`).
    fn in_order(
        &self,
        tokens: &[Token<'_>],
        places: &[Vec<usize>],
        take: &mut impl FnMut(Place<'_>),
    ) {
        let (first, rest) = (&places[0], &places[1..]);
        for &start in first {
            let mut found = vec![start];
            let mut end = tokens[start].position + 1;
            let mut between = 0;
            for word in rest {
                let next = word.partition_point(|&at| tokens[at].position < end);
                let Some(&next) = word.get(next) else {
                    return;
                };
                between += tokens[next].position - end;
                end = tokens[next].position + 1;
                found.push(next);
            }
            if between <= self.slop {
                take(Place {
                    first: tokens[start].position,
                    last: end - 1,
                    tokens: &found,
                });
            }
        }
    }

    /// A window over one place of each word, whose first word moves on (`NearSpansUnordered`).
    fn in_any_order(
        &self,
        tokens: &[Token<'_>],
        places: &[Vec<usize>],
        take: &mut impl FnMut(Place<'_>),
    ) {
        let position = |word: usize, at: usize| places[word].get(at).map(|&at| tokens[at].position);
        let mut window = vec![0; places.len()];
        // Which of two words at one position comes first decides what is marked.
        let mut queue = Heap::default();
        for word in 0..places.len() {
            queue.add(position(word, 0).unwrap_or(0), word);
        }
        let mut last = queue.entries().iter().map(|(at, _)| *at).max().unwrap_or(0);
        while let Some(&(first, word)) = queue.first() {
            if last < first + places.len() + self.slop {
                let found = places.iter().zip(&window).map(|(word, &at)| word[at]);
                let found: Vec<usize> = found.collect();
                take(Place {
                    first,
                    last,
                    tokens: &found,
                });
            }
            window[word] += 1;
            let Some(next) = position(word, window[word]) else {
                return;
            };
            last = last.max(next);
            queue.replace_first((next, word));
        }
    }
}

/// The tokens that `is` accepts, the longest one of those at a position.
pub fn matching(tokens: &[Token<'_>], is: impl Fn(&str) -> bool) -> Vec<usize> {
    let mut found: Vec<usize> = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        if !is(&token.text) {
            continue;
        }
        match found.last_mut() {
            Some(last) if tokens[*last].position == token.position => {
                if tokens[*last].end < token.end {
                    *last = at;
                }
            }
            _ => found.push(at),
        }
    }
    found
}
