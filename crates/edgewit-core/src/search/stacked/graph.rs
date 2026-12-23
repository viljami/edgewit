//! The ways through words of which some span several places: Lucene's `GraphTokenStreamFiniteStrings`. The places between
//! words are numbered, and each word leads from one to a later one.

use std::collections::{BTreeMap, BTreeSet};

use crate::analysis::Token;

/// A word, and where it leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Edge {
    token: usize,
    to: usize,
}

#[derive(Debug)]
pub(super) struct Graph {
    /// The words that lead from each place, in the order of the text: those on a way from the start to the end.
    from: BTreeMap<usize, Vec<Edge>>,
    /// How far each word is after the one before it on its way.
    steps: Vec<u32>,
    end: usize,
}

impl Graph {
    pub fn of(tokens: &[Token]) -> Self {
        let mut edges: BTreeMap<usize, Vec<Edge>> = BTreeMap::new();
        let mut steps = Vec::with_capacity(tokens.len());
        // The place the next word leads from, how many places the last one left out, and the step to it.
        let (mut next, mut gap, mut step) = (0, 0, 1);
        let mut end = 0;
        let mut last = None;
        for (token, found) in tokens.iter().enumerate() {
            let increment = last.map_or(found.position + 1, |last| found.position - last);
            last = Some(found.position);
            let from = if increment == 0 {
                next - 1 - gap
            } else {
                gap = size(increment - 1);
                step = increment;
                next
            };
            let to = from + size(found.length) + gap;
            edges.entry(from).or_default().push(Edge { token, to });
            steps.push(step);
            next = from + gap + 1;
            end = end.max(to);
        }
        let mut reached = BTreeSet::from([0]);
        edges.retain(|from, edges| {
            let is_reached = reached.contains(from);
            if is_reached {
                reached.extend(edges.iter().map(|edge| edge.to));
            }
            is_reached
        });
        let mut leads = BTreeSet::from([end]);
        for (from, edges) in edges.iter_mut().rev() {
            edges.retain(|edge| leads.contains(&edge.to));
            if !edges.is_empty() {
                leads.insert(*from);
            }
        }
        edges.retain(|_, edges| !edges.is_empty());
        Self {
            from: edges,
            steps,
            end,
        }
    }

    pub fn end(&self) -> usize {
        self.end
    }

    pub fn step(&self, token: usize) -> u32 {
        self.steps[token]
    }

    fn edges(&self, place: usize) -> &[Edge] {
        self.from.get(&place).map_or(&[], Vec::as_slice)
    }

    /// The words that lead from `place`.
    pub fn at(&self, place: usize) -> impl Iterator<Item = usize> {
        self.edges(place).iter().map(|edge| edge.token)
    }

    /// Whether the words from `place` lead to different places.
    pub fn forks(&self, place: usize) -> bool {
        let edges = self.edges(place);
        edges.windows(2).any(|pair| pair[0].to != pair[1].to)
    }

    /// The parts of the text between the places that every way goes through; none when there is no way.
    pub fn sections(&self) -> Vec<(usize, usize)> {
        let mut sections = Vec::new();
        let (mut start, mut furthest) = (0, 0);
        for (from, edges) in &self.from {
            if *from == furthest && furthest > start {
                sections.push((start, furthest));
                start = furthest;
            }
            furthest = edges.iter().fold(furthest, |to, edge| to.max(edge.to));
        }
        if furthest > start {
            sections.push((start, furthest));
        }
        sections
    }

    /// The ways from `start` to `end`, each the words on it, in the order of the text; `most` of them at most.
    pub fn ways(&self, start: usize, end: usize, most: usize) -> Vec<Vec<usize>> {
        let mut ways = Vec::new();
        let mut way: Vec<usize> = Vec::new();
        // The words to try next at each place of the way.
        let mut open = vec![self.edges(start).iter()];
        while let Some(next) = open.last_mut() {
            let Some(edge) = next.next() else {
                open.pop();
                way.pop();
                continue;
            };
            way.push(edge.token);
            if edge.to == end {
                ways.push(way.clone());
                if ways.len() == most {
                    break;
                }
                way.pop();
            } else {
                open.push(self.edges(edge.to).iter());
            }
        }
        ways
    }
}

fn size(n: u32) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests;
