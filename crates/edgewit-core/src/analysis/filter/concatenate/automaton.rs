//! What `concatenate_graph` needs of Lucene's `Automaton` and `Operations`: states with bytes between them, none of
//! which leads back.

use std::collections::{BTreeMap, HashMap, VecDeque};

use crate::analysis::budget::Budget;

/// The number of a state. The first is where a text starts.
pub type State = usize;

/// A byte, and where it leads to. Those of one state are in order, each once, but while they are written.
type Edge = (u8, State);

/// States, and the bytes that lead from one to another.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Automaton {
    edges: Vec<Vec<Edge>>,
    /// Whether a text can end at each state.
    ends: Vec<bool>,
}

/// Why there is no clear way to each text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unclear {
    /// It takes more effort than it may.
    TooComplex,
    /// The budget is spent.
    TooLong,
}

impl Automaton {
    /// Another state, which leads nowhere.
    pub fn state(&mut self) -> State {
        self.edges.push(Vec::new());
        self.ends.push(false);
        self.edges.len() - 1
    }

    pub fn end_at(&mut self, state: State) {
        self.ends[state] = true;
    }

    pub fn is_end(&self, state: State) -> bool {
        self.ends[state]
    }

    /// The bytes that lead from `state`, and where to.
    pub fn leading_from(&self, state: State) -> &[Edge] {
        &self.edges[state]
    }

    pub fn lead(&mut self, from: State, byte: u8, to: State) {
        let edges = &mut self.edges[from];
        if let Err(place) = edges.binary_search(&(byte, to)) {
            edges.insert(place, (byte, to));
        }
    }

    /// Lets `from` do what `to` does.
    pub fn join(&mut self, from: State, to: State) {
        let mut edges = self.edges[to].clone();
        edges.append(&mut self.edges[from]);
        edges.sort_unstable();
        edges.dedup();
        self.edges[from] = edges;
        self.ends[from] |= self.ends[to];
    }

    pub fn states(&self) -> usize {
        self.edges.len()
    }

    /// Lucene's number of transitions: neighbouring bytes that lead to one state are one.
    pub fn transitions(&self) -> usize {
        let starts = |edges: &Vec<Edge>| {
            let is_first = |(byte, to): &Edge| {
                byte.checked_sub(1)
                    .is_none_or(|before| edges.binary_search(&(before, *to)).is_err())
            };
            edges.iter().filter(|edge| is_first(edge)).count()
        };
        self.edges.iter().map(starts).sum()
    }

    /// The states that the first one leads to, each after all that it leads to itself.
    pub fn last_first(&self) -> Vec<State> {
        let mut seen = vec![false; self.states()];
        let mut found = Vec::new();
        let mut open = vec![(0, self.edges[0].iter())];
        seen[0] = true;
        while let Some((state, next)) = open.last_mut() {
            if let Some((_, to)) = next.next() {
                if !std::mem::replace(&mut seen[*to], true) {
                    open.push((*to, self.edges[*to].iter()));
                }
            } else {
                found.push(*state);
                open.pop();
            }
        }
        found
    }

    /// Whether each byte leads to one state at most.
    fn is_clear(&self) -> bool {
        let is_clear = |edges: &Vec<Edge>| edges.windows(2).all(|pair| pair[0].0 < pair[1].0);
        self.edges.iter().all(is_clear)
    }

    /// The same texts with one way to each.
    ///
    /// # Errors
    ///
    /// When finding the ways takes `effort` or more, which is the number of states in the sets that Lucene looks at.
    pub fn cleared(&self, effort: i64, budget: &mut Budget) -> Result<Self, Unclear> {
        let mut found = Self::default();
        found.state();
        found.ends[0] = self.ends[0];
        let mut known = HashMap::from([(vec![0], 0)]);
        let mut open = VecDeque::from([(vec![0], 0)]);
        let mut left = effort;
        while let Some((states, from)) = open.pop_front() {
            left -= i64::try_from(states.len()).unwrap_or(i64::MAX);
            if left <= 0 {
                return Err(Unclear::TooComplex);
            }
            let mut leading: BTreeMap<u8, Vec<State>> = BTreeMap::new();
            for (byte, to) in states.iter().flat_map(|state| &self.edges[*state]) {
                leading.entry(*byte).or_default().push(*to);
            }
            for (byte, mut states) in leading {
                states.sort_unstable();
                states.dedup();
                let to = if let Some(to) = known.get(&states) {
                    *to
                } else {
                    if !budget.spend(states.len() * 2 * size_of::<State>()) {
                        return Err(Unclear::TooLong);
                    }
                    let to = found.state();
                    found.ends[to] = states.iter().any(|state| self.ends[*state]);
                    known.insert(states.clone(), to);
                    open.push_back((states, to));
                    to
                };
                found.edges[from].push((byte, to));
            }
        }
        Ok(found)
    }

    /// Itself, or the same texts with one way to each when there are several.
    ///
    /// # Errors
    ///
    /// Those of [`Self::cleared`], with itself.
    pub fn clear(self, effort: i64, budget: &mut Budget) -> Result<Self, (Self, Unclear)> {
        if self.is_clear() {
            return Ok(self);
        }
        self.cleared(effort, budget).map_err(|why| (self, why))
    }

    /// Gives `take` each text in Lucene's order, by its bytes and a longer one before its start, until it returns
    /// `false`. There must be one way to each.
    pub fn each_text(&self, mut take: impl FnMut(&[u8]) -> bool) {
        let live = self.live();
        let mut text = Vec::new();
        let mut open = vec![(0, self.edges[0].iter())];
        while let Some((state, edges)) = open.last_mut() {
            if let Some((byte, to)) = edges.find(|(_, to)| live[*to]) {
                text.push(*byte);
                open.push((*to, self.edges[*to].iter()));
                continue;
            }
            if self.ends[*state] && !take(&text) {
                return;
            }
            open.pop();
            text.pop();
        }
    }

    /// Which states lead to an end. Lucene tries the others too, each way to them.
    fn live(&self) -> Vec<bool> {
        let mut live = vec![false; self.states()];
        for state in self.last_first() {
            live[state] = self.ends[state] || self.edges[state].iter().any(|(_, to)| live[*to]);
        }
        live
    }
}

#[cfg(test)]
mod tests;
