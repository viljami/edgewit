//! What the text of a query means when its analyzer puts several words at one place, such as synonyms, or words that
//! span several places, as `ny` does next to `new york` (ADR 0147). A place with several words is one clause, as Lucene's
//! `SynonymQuery` is; where the ways through the text differ in length, each way is a phrase.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match/#synonyms>

use super::{
    full_text::{LongSynonyms, Operator},
    limits::max_clauses,
    places::{Place, Places},
    query::{Bool, Query},
    query_string,
    spans::{Span, Spans},
};
use crate::analysis::{Analyzer, Token};
use graph::Graph;

pub(in crate::search) mod graph;

/// The words of a text of which some share a place.
pub struct Stacked {
    tokens: Vec<Token>,
    /// Whether the ways through the words may differ in length.
    graph: bool,
    /// Whether the last word ends where the analyzer stopped reading.
    ends: bool,
}

/// What makes the queries for the words at one place, for one field or for several searched as one.
pub trait Leaves {
    fn word(&self, word: String) -> Query;
    /// Any of `words`, as if they were one.
    fn any(&self, words: Vec<String>) -> Query;
    fn start(&self, start: String) -> Query;
    fn phrase(&self, places: Vec<Place>, slop: u32) -> Query;
    /// A phrase whose last place holds starts of words.
    fn phrase_start(&self, places: Vec<Place>, slop: u32) -> Query;
}

/// How the words of a `match` become clauses.
#[derive(Clone, Copy)]
pub struct Clauses {
    pub operator: Operator,
    /// Whether the last word is the start of one.
    pub last_is_start: bool,
    /// `auto_generate_synonyms_phrase_query`: whether the words of a longer way must stand side by side.
    pub long_synonyms: LongSynonyms,
}

/// How the words of a `match_phrase` or a `match_phrase_prefix` follow each other in `field`.
pub struct Phrase<'a> {
    pub field: &'a str,
    pub slop: u32,
    /// How many words the last one may stand for, when it is the start of one.
    pub max_expansions: Option<usize>,
}

impl Stacked {
    /// The words of `text`, or `None` when each has a place of its own.
    #[must_use]
    pub fn of(analyzer: &Analyzer, text: &str) -> Option<Self> {
        if !analyzer.stacks() {
            return None;
        }
        let (tokens, flat, ends) = analyzer.analyze_query(text);
        let graph = tokens.len() > 1 && !flat && tokens.iter().any(|token| token.length > 1);
        let shared = tokens
            .windows(2)
            .any(|pair| pair[0].position == pair[1].position);
        (graph || shared).then_some(Self {
            tokens,
            graph,
            ends,
        })
    }

    /// The words of `text`, each with a place of its own; `None` without any.
    #[must_use]
    pub fn single(analyzer: &Analyzer, text: &str) -> Option<Self> {
        let (tokens, _, ends) = analyzer.analyze_query(text);
        (!tokens.is_empty()).then_some(Self {
            tokens,
            graph: false,
            ends,
        })
    }

    /// The query of a `match`.
    #[must_use]
    pub fn clauses(&self, leaves: &dyn Leaves, how: Clauses) -> Query {
        if self.graph {
            return self.graph_clauses(leaves, how);
        }
        let mut places = places(self.tokens.iter().map(|token| (token.position, token)));
        if self.last_position() == 0 {
            // OpenSearch takes no start of a word here.
            return leaves.any(places.pop().unwrap_or_default().words);
        }
        let last = places.len() - 1;
        let clauses = places.into_iter().enumerate().map(|(at, mut place)| {
            if place.words.len() > 1 {
                return leaves.any(place.words);
            }
            let word = place.words.pop().unwrap_or_default();
            // It is a whole one when something follows it, such as a space.
            if at == last && how.last_is_start && self.ends {
                leaves.start(word)
            } else {
                leaves.word(word)
            }
        });
        joined(clauses.collect(), how.operator)
    }

    /// The query of a phrase.
    #[must_use]
    pub fn phrase(&self, leaves: &dyn Leaves, how: &Phrase<'_>) -> Query {
        if !self.graph {
            // Lucene's `MultiPhraseQuery` forgets the words dropped before the first.
            let first = self.tokens.first().map_or(0, |token| token.position);
            let steps = self
                .tokens
                .iter()
                .map(|token| (token.position - first, token));
            let mut places = places(steps);
            if how.max_expansions.is_some() {
                return leaves.phrase_start(places, how.slop);
            }
            if self.last_position() == 0 {
                return leaves.any(places.pop().unwrap_or_default().words);
            }
            if let [token] = self.tokens.as_slice() {
                return leaves.word(token.text.clone());
            }
            return leaves.phrase(places, how.slop);
        }
        let graph = Graph::of(&self.tokens);
        if how.slop > 0 {
            let ways = graph.ways(0, graph.end(), max_clauses() + 1);
            let phrases = ways
                .iter()
                .map(|way| self.way(leaves, &graph, way, how.max_expansions.is_some(), how.slop));
            return joined(phrases.collect(), Operator::Or);
        }
        let sections = graph.sections();
        let mut parts: Vec<Span> = sections
            .iter()
            .map(|&(start, end)| {
                let expansions = how.max_expansions.filter(|_| end == graph.end());
                self.section(&graph, (start, end), expansions)
            })
            .collect();
        let span = if parts.len() == 1 {
            parts.remove(0)
        } else {
            Span::Near(parts)
        };
        if sections.is_empty() {
            return query_string::nothing();
        }
        Query::Spans(Spans {
            field: how.field.to_owned(),
            span,
            boost: 1.0,
        })
    }

    fn last_position(&self) -> u32 {
        self.tokens.last().map_or(0, |token| token.position)
    }

    fn text(&self, token: usize) -> String {
        self.tokens[token].text.clone()
    }

    fn graph_clauses(&self, leaves: &dyn Leaves, how: Clauses) -> Query {
        let graph = Graph::of(&self.tokens);
        let mut clauses = Vec::new();
        for (start, end) in graph.sections() {
            let is_start = how.last_is_start && end == graph.end();
            if graph.forks(start) {
                let ways = graph.ways(start, end, max_clauses() + 1);
                let mut ways: Vec<Query> = ways
                    .iter()
                    .map(|way| {
                        if how.long_synonyms == LongSynonyms::Phrases {
                            return self.way(leaves, &graph, way, is_start, 0);
                        }
                        let words = way.iter().map(|&token| leaves.word(self.text(token)));
                        let mut words: Vec<Query> = words.collect();
                        if words.len() == 1 {
                            return words.remove(0);
                        }
                        joined(words, Operator::And)
                    })
                    .collect();
                clauses.push(if ways.len() == 1 {
                    ways.remove(0)
                } else {
                    joined(ways, Operator::Or)
                });
                continue;
            }
            let mut words: Vec<String> = graph.at(start).map(|token| self.text(token)).collect();
            clauses.push(match words.len() {
                1 if is_start => leaves.start(words.remove(0)),
                1 => leaves.word(words.remove(0)),
                _ => leaves.any(words),
            });
        }
        if clauses.is_empty() {
            return query_string::nothing();
        }
        joined(clauses, how.operator)
    }

    /// One way through the text as a phrase, or as its one word.
    fn way(
        &self,
        leaves: &dyn Leaves,
        graph: &Graph,
        way: &[usize],
        last_is_start: bool,
        slop: u32,
    ) -> Query {
        // How many places from the first the word before was, starting one before it.
        let mut before = 0;
        let steps = way.iter().map(|&token| {
            before += graph.step(token);
            (before.saturating_sub(1), &self.tokens[token])
        });
        let places = places(steps);
        if last_is_start {
            return leaves.phrase_start(places, slop);
        }
        match way {
            [token] => leaves.word(self.text(*token)),
            _ => leaves.phrase(places, slop),
        }
    }

    /// What stands between two places that every way goes through.
    fn section(
        &self,
        graph: &Graph,
        (start, end): (usize, usize),
        max_expansions: Option<usize>,
    ) -> Span {
        let word = |token: usize, is_last: bool| match max_expansions {
            Some(max_expansions) if is_last => Span::Start {
                start: self.text(token),
                max_expansions,
            },
            _ => Span::Word(self.text(token)),
        };
        let mut found: Vec<Span> = if graph.forks(start) {
            let ways = graph.ways(start, end, max_clauses() + 1);
            ways.iter()
                .map(|way| {
                    let mut parts = Vec::with_capacity(way.len());
                    for (at, &token) in way.iter().enumerate() {
                        if graph.step(token) > 1 {
                            parts.push(Span::Gap(graph.step(token) - 1));
                        }
                        parts.push(word(token, at + 1 == way.len()));
                    }
                    if parts.len() == 1 {
                        parts.remove(0)
                    } else {
                        Span::Near(parts)
                    }
                })
                .collect()
        } else {
            graph.at(start).map(|token| word(token, true)).collect()
        };
        if found.len() == 1 && !graph.forks(start) {
            return found.remove(0);
        }
        Span::Any(found)
    }
}

/// A `bool` that asks for all of `clauses`, or for any of them.
fn joined(clauses: Vec<Query>, operator: Operator) -> Query {
    let (must, should) = match operator {
        Operator::And => (clauses, Vec::new()),
        Operator::Or => (Vec::new(), clauses),
    };
    Query::Bool(Bool {
        must,
        should,
        boost: 1.0,
        ..Bool::default()
    })
}

/// The words by place, which is that of a phrase's first word when an analyzer dropped one before it.
fn places<'t>(tokens: impl IntoIterator<Item = (u32, &'t Token)>) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::new();
    for (position, token) in tokens {
        match places.last_mut() {
            Some(place) if place.position == position => place.words.push(token.text.clone()),
            _ => places.push(Place {
                words: vec![token.text.clone()],
                position,
            }),
        }
    }
    places
}

/// `query`, which stands for a whole `match`, `match_phrase` or `match_phrase_prefix`, with the boost and the
/// `minimum_should_match` of that.
#[must_use]
pub fn whole(mut query: Query, by: f32, minimum_should_match: Option<&str>) -> Query {
    match &mut query {
        Query::Bool(bool) => {
            bool.boost = by;
            bool.minimum_should_match = minimum_should_match.map(str::to_owned);
        }
        Query::Term { boost, .. }
        | Query::Terms { boost, .. }
        | Query::Places(Places { boost, .. })
        | Query::Spans(Spans { boost, .. }) => *boost = by,
        Query::InBitmap(query) => query.boost = by,
        // Those that find nothing, and those of several fields, which have boosts of their own.
        _ => {}
    }
    query
}

#[cfg(test)]
pub(super) mod tests;
