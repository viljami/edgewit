//! The words of a phrase to mark: those that stand together as the phrase asks, found as Lucene's highlighter finds
//! them, with a span query (`SpanNearQuery`) in place of the phrase.

use super::{
    super::spans::{Found, Of, Span, any, near},
    marker::Token,
    terms::Word,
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
    /// Sets in `marked` the tokens of every place the phrase is at.
    pub fn mark(&self, tokens: &[Token<'_>], marked: &mut [bool]) {
        let places: Vec<Vec<usize>> = self
            .words
            .iter()
            .map(|word| matching(tokens, |token| word.is(token)))
            .collect();
        if places.iter().any(Vec::is_empty) {
            return;
        }
        if self.ordered {
            self.in_order(tokens, &places, marked);
        } else {
            self.in_any_order(tokens, &places, marked);
        }
    }

    /// From each place of the first word, the nearest place of each next one (`NearSpansOrdered`).
    fn in_order(&self, tokens: &[Token<'_>], places: &[Vec<usize>], marked: &mut [bool]) {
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
                for at in found {
                    marked[at] = true;
                }
            }
        }
    }

    /// A window over one place of each word, whose first word moves on (`NearSpansUnordered`).
    fn in_any_order(&self, tokens: &[Token<'_>], places: &[Vec<usize>], marked: &mut [bool]) {
        let position = |word: usize, at: usize| places[word].get(at).map(|&at| tokens[at].position);
        let mut window = vec![0; places.len()];
        let mut queue = Queue::default();
        for word in 0..places.len() {
            queue.add(position(word, 0).unwrap_or(0), word);
        }
        let mut last = queue.0.iter().map(|(at, _)| *at).max().unwrap_or(0);
        while let Some(&(first, word)) = queue.0.first() {
            if last < first + places.len() + self.slop {
                for (word, &at) in places.iter().zip(&window) {
                    marked[word[at]] = true;
                }
            }
            window[word] += 1;
            let Some(next) = position(word, window[word]) else {
                return;
            };
            last = last.max(next);
            queue.move_first(next);
        }
    }
}

/// Sets in `marked` the tokens of every place `span` is at.
pub fn mark_spans(span: &Span, tokens: &[Token<'_>], marked: &mut [bool]) {
    for found in find(span, tokens) {
        for at in found.marks {
            marked[at] = true;
        }
    }
}

/// Where `span` is among `tokens`, with the tokens that it takes there.
fn find(span: &Span, tokens: &[Token<'_>]) -> Vec<Found<Vec<usize>>> {
    let words = |is: &dyn Fn(&str) -> bool| -> Vec<Found<Vec<usize>>> {
        let found = matching(tokens, is).into_iter();
        found
            .map(|at| {
                let start = u32::try_from(tokens[at].position).unwrap_or(u32::MAX - 1);
                Found {
                    start,
                    end: start + 1,
                    marks: vec![at],
                }
            })
            .collect()
    };
    match span {
        Span::Word(word) => words(&|token| token == word),
        Span::Start { start, .. } => words(&|token| token.starts_with(start)),
        Span::Any(parts) => any(parts.iter().map(|part| find(part, tokens)).collect()),
        Span::Near(parts) => {
            let parts: Vec<Of<Vec<usize>>> = parts
                .iter()
                .map(|part| match part {
                    Span::Gap(width) => Of::Gap(*width),
                    part => Of::Found(find(part, tokens)),
                })
                .collect();
            near(&parts)
        }
        Span::Gap(_) => Vec::new(),
    }
}

/// The tokens that `is` accepts, the longest one of those at a position.
fn matching(tokens: &[Token<'_>], is: impl Fn(&str) -> bool) -> Vec<usize> {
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

/// Words by position, the first one first, as a binary heap. Which of two words at one position comes first decides
/// what is marked, so it is Lucene's `PriorityQueue` step by step.
#[derive(Default)]
struct Queue(Vec<(usize, usize)>);

impl Queue {
    fn before(&self, a: usize, b: usize) -> bool {
        self.0[a].0 < self.0[b].0
    }

    fn add(&mut self, position: usize, word: usize) {
        let mut at = self.0.len();
        self.0.push((position, word));
        while at > 0 && self.before(at, (at - 1) / 2) {
            self.0.swap(at, (at - 1) / 2);
            at = (at - 1) / 2;
        }
    }

    /// The first word is at `position` now.
    fn move_first(&mut self, position: usize) {
        self.0[0].0 = position;
        let mut at = 0;
        loop {
            let (left, right) = (2 * at + 1, 2 * at + 2);
            let next = if right < self.0.len() && self.before(right, left) {
                right
            } else {
                left
            };
            if next >= self.0.len() || !self.before(next, at) {
                return;
            }
            self.0.swap(at, next);
            at = next;
        }
    }
}
