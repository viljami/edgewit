//! Finds the longest token from a place on, as the scanners that `JFlex` generates do: it goes from state to state until no
//! token goes on, and takes the last place where one could end.
//!
//! `a.a.a.a` may be the start of an address up to its last character, so each token would read the rest of the text
//! again. What was read past the end of a token is therefore remembered: a scan that comes to the same state at the same
//! place goes on where the scan before it stopped.

use std::collections::VecDeque;

use super::tables::{NONE, Tables};

/// The class of the second half of a character that takes two units of UTF-16.
const HALF: u8 = u8::MAX;
/// How many [`Path`]s are remembered. The scans from different places can go through different states, and take turns:
/// eight are enough for all pairs of characters and parts of addresses.
const PATHS: usize = 8;
/// How many units a scan must have read past the next token's start to be remembered.
const LONG: usize = 8;

/// The states that a scan went through.
#[derive(Default)]
struct Path {
    /// The first unit that a character of it ends at.
    from: usize,
    /// The state after the character that ends at each unit from there on; [`NONE`] inside a character.
    states: VecDeque<u16>,
    /// The end and the action of the longest token.
    found: Option<(usize, u16)>,
    /// Whether no token goes on from there. Else the scan ended because it may not read more.
    is_dead: bool,
}

impl Path {
    fn goes_through(&self, at: usize, state: u16) -> bool {
        let place = at.checked_sub(self.from);
        place.and_then(|place| self.states.get(place)) == Some(&state)
    }

    /// The last unit, and the state there.
    fn end(&self) -> Option<(usize, u16)> {
        let state = self.states.back()?;
        Some((self.from + self.states.len() - 1, *state))
    }

    /// Goes on to `state` at the unit `at`.
    fn push(&mut self, at: usize, state: u16) {
        if self.states.is_empty() {
            self.from = at;
        }
        self.states.resize(at - self.from, NONE);
        self.states.push_back(state);
    }

    /// Puts the units and states of `own`, which end before the unit `at`, before those from there on.
    fn start_with(&mut self, own: &[(usize, u16)], at: usize) {
        self.states.drain(..at - self.from);
        self.from = at;
        for (unit, state) in own.iter().rev() {
            while self.from > unit + 1 {
                self.states.push_front(NONE);
                self.from -= 1;
            }
            self.states.push_front(*state);
            self.from = *unit;
        }
    }
}

pub struct Scanner<'a> {
    tables: &'static Tables,
    text: &'a str,
    /// The class of the character at each unit of UTF-16.
    classes: Vec<u8>,
    /// The newest one is the last.
    paths: VecDeque<Path>,
    /// The units and states of the last scan, up to where it came to one of `paths`.
    own: Vec<(usize, u16)>,
    /// How the last scan ended, without its states, when it is in none of `paths`.
    last: Option<Path>,
    /// A unit and the byte it is at. Both only grow.
    at: (usize, usize),
    #[cfg(test)]
    steps: usize,
}

impl<'a> Scanner<'a> {
    pub fn new(tables: &'static Tables, text: &'a str) -> Self {
        let mut classes = Vec::with_capacity(text.len());
        for c in text.chars() {
            classes.push(tables.class(c));
            if c.len_utf16() == 2 {
                classes.push(HALF);
            }
        }
        Self {
            tables,
            text,
            classes,
            paths: VecDeque::new(),
            own: Vec::new(),
            last: None,
            at: (0, 0),
            #[cfg(test)]
            steps: 0,
        }
    }

    /// The end and the action of the longest token from the unit `start` on that has at most `max` units; `None` at the
    /// end of the text, or when not even one character fits. `start` is never before that of the scan before.
    pub fn longest(&mut self, state: u16, start: usize, max: usize) -> Option<(usize, u16)> {
        let mut end = start.saturating_add(max).min(self.classes.len());
        if self.classes.get(end) == Some(&HALF) {
            end -= 1;
        }
        self.remember(start);
        let mut found = None;
        let (mut at, mut state) = (start, state);
        let mut is_dead = false;
        // The path that this scan goes on in.
        let mut joined: Option<usize> = None;
        while at < end {
            #[cfg(test)]
            {
                self.steps += 1;
            }
            state = self.tables.next(state, self.classes[at]);
            if state == NONE {
                is_dead = true;
                break;
            }
            at += 1;
            if self.classes.get(at) == Some(&HALF) {
                at += 1;
            }
            let action = self.tables.action(state);
            if action != 0 {
                found = Some((at, action));
            }
            if let Some(path) = joined.and_then(|joined| self.paths.get_mut(joined)) {
                path.push(at, state);
                continue;
            }
            joined = self
                .paths
                .iter()
                .position(|path| path.goes_through(at, state));
            let Some(path) = joined.and_then(|joined| self.paths.get_mut(joined)) else {
                self.own.push((at, state));
                continue;
            };
            path.start_with(&self.own, at);
            found = path.found.filter(|(end, _)| *end > at).or(found);
            (at, state) = path.end().unwrap_or((at, state));
            if path.is_dead {
                is_dead = true;
                break;
            }
        }
        if let Some(path) = joined.and_then(|joined| self.paths.get_mut(joined)) {
            (path.found, path.is_dead) = (found, is_dead);
        } else {
            self.last = Some(Path {
                found,
                is_dead,
                ..Path::default()
            });
        }
        found
    }

    /// Keeps the last scan if it read far past `start`, where the next one starts.
    fn remember(&mut self, start: usize) {
        if let Some(mut last) = self.last.take()
            && self.own.last().is_some_and(|(end, _)| *end >= start + LONG)
        {
            for (unit, state) in self.own.iter().filter(|(unit, _)| *unit > start) {
                last.push(*unit, *state);
            }
            if self.paths.len() == PATHS {
                self.paths.pop_front();
            }
            self.paths.push_back(last);
        }
        self.own.clear();
    }

    /// The unit after `count` characters from the unit `from` on.
    pub fn after(&self, from: usize, count: usize) -> usize {
        let rest = self.classes[from..].iter().enumerate();
        let mut starts = rest.filter(|(_, class)| **class != HALF);
        starts
            .nth(count)
            .map_or(self.classes.len(), |(units, _)| from + units)
    }

    /// The unit where the character before the unit `end` starts.
    pub fn before(&self, end: usize) -> usize {
        let last = end.saturating_sub(1);
        if self.classes.get(last) == Some(&HALF) {
            last - 1
        } else {
            last
        }
    }

    /// The byte that the unit `unit` starts at, which is not before the one asked for last.
    pub fn byte(&mut self, unit: usize) -> usize {
        for c in self.text[self.at.1..].chars() {
            if self.at.0 >= unit {
                break;
            }
            self.at.0 += c.len_utf16();
            self.at.1 += c.len_utf8();
        }
        self.at.1
    }
}

#[cfg(test)]
mod tests;
