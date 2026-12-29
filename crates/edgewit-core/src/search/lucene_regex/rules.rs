//! How a regular expression is read, and how large it may be: `flags` and `max_determinized_states`.

use super::{ALL, Regex};
use crate::error::IndexError;

/// The largest automaton an expression may imply unless a query says otherwise, OpenSearch's default. Matching gets
/// slower with nested repetitions, such as those of `(a{1,1000}){1000}`, so a larger one is refused with OpenSearch's
/// `too_complex_to_determinize_exception`.
pub const MAX_DETERMINIZED_STATES: usize = 10_000;

/// The most a query may ask for, OpenSearch's ceiling.
const CEILING: i32 = 1_000_000;

/// The syntax of an expression, and the largest automaton it may imply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rules {
    pub flags: u32,
    pub most_states: usize,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            flags: ALL,
            most_states: MAX_DETERMINIZED_STATES,
        }
    }
}

impl Rules {
    /// Sets the `max_determinized_states` of a `query`. Fewer than the default change nothing: OpenSearch counts the
    /// work of making an automaton, which matching here does not do.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a negative number and for one above a million.
    pub fn allow(&mut self, query: &str, states: i32) -> Result<(), IndexError> {
        if states > CEILING {
            return Err(IndexError::illegal_argument(format!(
                "[{query}] max_determinized_states cannot exceed [{CEILING}] but was [{states}]"
            )));
        }
        let given = usize::try_from(states).map_err(|_| {
            IndexError::illegal_argument(format!(
                "[{query}] max_determinized_states cannot be negative but was [{states}]"
            ))
        })?;
        self.most_states = given.max(MAX_DETERMINIZED_STATES);
        Ok(())
    }

    /// Refuses an expression that implies a larger automaton.
    ///
    /// # Errors
    ///
    /// Why, much as Lucene says it.
    pub fn check(self, regex: &Regex) -> Result<(), String> {
        if regex.states() <= self.most_states {
            return Ok(());
        }
        Err(format!(
            "Determinizing automaton would require more than {} states.",
            self.most_states
        ))
    }
}

#[cfg(test)]
mod tests;
