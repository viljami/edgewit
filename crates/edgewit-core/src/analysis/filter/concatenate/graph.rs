//! Lucene's `TokenStreamToAutomaton`: the tokens of a text as the bytes between their positions, and
//! `ConcatenateGraphFilter.replaceSep`, which writes the separators.

use std::collections::BTreeMap;

use super::automaton::{Automaton, State};
use crate::analysis::token::Step;

/// What stands between two tokens, and for a position without one. A token that has either byte is cut there, as in
/// Lucene.
const SEPARATOR: u8 = 0x1f;
const HOLE: u8 = 0x1e;

/// The most states that [`of`] makes for them.
pub fn states(steps: &[Step], after: u32) -> usize {
    let gaps = steps.iter().map(|(step, _)| *step).chain([after]);
    let places = gaps.fold(1, u32::saturating_add);
    let places = usize::try_from(places).unwrap_or(usize::MAX);
    let bytes = steps.iter().map(|(_, token)| token.text.len() * 2 + 1);
    places.saturating_mul(2).saturating_add(bytes.sum())
}

/// The states of a position.
#[derive(Debug, Clone, Copy, Default)]
struct Position {
    /// Where the tokens that end before it lead to.
    arriving: Option<State>,
    /// Where its tokens start.
    leaving: Option<State>,
}

/// The ways through `steps`, with `after` positions behind them. The tokens have `separator` between them, and twice for
/// one that they have themselves. Only with `holes` do positions without a token count.
pub fn of(steps: &[Step], after: u32, separator: Option<u8>, holes: bool) -> Automaton {
    let mut graph = Graph::default();
    graph.ways.state();
    let mut position = None;
    let mut leaving = 0;
    for (number, (step, token)) in steps.iter().enumerate() {
        // The first token is always at a position of its own.
        let step = if number == 0 { (*step).max(1) } else { *step };
        let step = if holes { step } else { step.min(1) };
        if step > 0 {
            let place = position.map_or(step - 1, |position: u32| position + step);
            leaving = graph.leave(place, step > 1);
            position = Some(place);
        }
        let end = position.unwrap_or(0).saturating_add(token.length);
        let arriving = graph.arriving(end);
        graph.write(leaving, arriving, token.text.as_bytes(), separator);
    }
    graph.finish(
        position.map_or(0, |position| position + 1),
        if holes { after } else { 0 },
    );
    with_separators(&graph.ways, separator)
}

#[derive(Debug, Default)]
struct Graph {
    ways: Automaton,
    positions: BTreeMap<u32, Position>,
}

impl Graph {
    fn at(&self, position: u32) -> Position {
        self.positions.get(&position).copied().unwrap_or_default()
    }

    /// Where the tokens that end before `position` lead to.
    fn arriving(&mut self, position: u32) -> State {
        let ways = &mut self.ways;
        let place = self.positions.entry(position).or_default();
        *place.arriving.get_or_insert_with(|| ways.state())
    }

    /// Where the tokens at `position`, the next one that has any, start; `gap` says that there are positions without any
    /// before it.
    fn leave(&mut self, position: u32, gap: bool) -> State {
        let arriving = self.at(position).arriving;
        let state = if arriving.is_none() && position == 0 {
            0
        } else {
            self.ways.state()
        };
        self.positions.entry(position).or_default().leaving = Some(state);
        if let Some(arriving) = arriving {
            self.ways.lead(arriving, SEPARATOR, state);
        }
        if position > 0 && (arriving.is_none() || gap) {
            self.fill(position);
        }
        state
    }

    /// Lucene's `addHoles`: leads to `position` from the last one before it that has tokens.
    fn fill(&mut self, mut position: u32) {
        while position > 0 {
            let place = self.at(position);
            let before = self.at(position - 1);
            if place.arriving.is_some() && before.leaving.is_some() {
                break;
            }
            let arriving = self.arriving(position);
            if let (None, Some(leaving)) = (place.arriving, place.leaving) {
                self.ways.lead(arriving, SEPARATOR, leaving);
            }
            let leaving = before.leaving.unwrap_or_else(|| {
                let state = if position == 1 { 0 } else { self.ways.state() };
                self.positions.entry(position - 1).or_default().leaving = Some(state);
                if let Some(arriving) = before.arriving {
                    self.ways.lead(arriving, SEPARATOR, state);
                }
                state
            });
            self.ways.lead(leaving, HOLE, arriving);
            position -= 1;
        }
    }

    /// Writes a token. One without letters leads nowhere.
    fn write(&mut self, from: State, to: State, text: &[u8], separator: Option<u8>) {
        let mut state = from;
        let mut bytes = text
            .iter()
            .flat_map(|byte| {
                std::iter::repeat_n(*byte, if Some(*byte) == separator { 2 } else { 1 })
            })
            .peekable();
        while let Some(byte) = bytes.next() {
            let next = if bytes.peek().is_some() {
                self.ways.state()
            } else {
                to
            };
            self.ways.lead(state, byte, next);
            state = next;
        }
    }

    /// Ends the text at each position from `next` on that a token leads to, after `holes` positions without one.
    fn finish(&mut self, next: u32, holes: u32) {
        let last = (holes > 0).then(|| {
            let first = self.ways.state();
            let mut state = first;
            for hole in 0..holes {
                if hole > 0 {
                    let after = self.ways.state();
                    self.ways.lead(state, SEPARATOR, after);
                    state = after;
                }
                let after = self.ways.state();
                self.ways.lead(state, HOLE, after);
                state = after;
            }
            self.ways.end_at(state);
            first
        });
        for place in self.positions.range(next..).map(|(_, place)| place) {
            match (place.arriving, last) {
                (Some(arriving), Some(last)) => self.ways.lead(arriving, SEPARATOR, last),
                (Some(arriving), None) => self.ways.end_at(arriving),
                (None, _) => {}
            }
        }
    }
}

/// `ways` with `separator` for each of its separators, and without the holes.
fn with_separators(ways: &Automaton, separator: Option<u8>) -> Automaton {
    let mut result = Automaton::default();
    for state in 0..ways.states() {
        result.state();
        if ways.is_end(state) {
            result.end_at(state);
        }
    }
    for state in ways.last_first() {
        for &(byte, to) in ways.leading_from(state) {
            match (byte, separator) {
                (SEPARATOR, Some(separator)) => result.lead(state, separator, to),
                (SEPARATOR, None) | (HOLE, _) => result.join(state, to),
                _ => result.lead(state, byte, to),
            }
        }
    }
    result
}

#[cfg(test)]
mod tests;
