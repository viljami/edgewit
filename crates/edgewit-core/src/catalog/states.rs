//! The states of an index that a wildcard reaches (`expand_wildcards`, ADRs 0110 and 0207), written into the wildcard
//! itself, so that everything that reads the expression, the permission check and the other nodes included, sees the
//! same indices. A run of stars matches what one star does; its length says the states.

use crate::error::IndexError;

/// Two stars reach open, closed and hidden indices, and a request that closed ones are not for skips those.
const HIDDEN_TOO: &str = "**";

/// This many stars and more are [`States`].
const NO_STATE: usize = 3;

/// The states `expand_wildcards` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct States {
    pub open: bool,
    pub closed: bool,
    /// Hidden indices too, of the other two states.
    pub hidden: bool,
}

impl States {
    /// What most requests that show an index's metadata expand to in OpenSearch when they do not say.
    pub const OPEN: Self = Self {
        open: true,
        closed: false,
        hidden: false,
    };

    /// No index at all.
    pub const NONE: Self = Self {
        open: false,
        closed: false,
        hidden: false,
    };

    /// Only closed indices, which a request for open ones refuses.
    pub(crate) const CLOSED: Self = Self {
        open: false,
        closed: true,
        hidden: false,
    };

    /// Reads the value of `expand_wildcards`: each state adds to the ones before it, and `none` takes them all back.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for an unknown state.
    pub fn parse(states: &str) -> Result<Self, IndexError> {
        let mut out = Self::NONE;
        for state in states.split(',').filter(|state| !state.is_empty()) {
            match state {
                "open" => out.open = true,
                "closed" => out.closed = true,
                "hidden" => out.hidden = true,
                "all" => out = Self::from_bits(7),
                "none" => out = Self::NONE,
                _ => {
                    return Err(IndexError::illegal_argument(format!(
                        "No valid expand wildcard value [{state}]"
                    )));
                }
            }
        }
        Ok(out)
    }

    /// `expr` with wildcards that reach these states.
    #[must_use]
    pub fn mark(self, expr: &str) -> String {
        with_stars(expr, &"*".repeat(NO_STATE + self.bits()))
    }

    /// The states [`States::mark`] wrote into `pattern`; `None` when nothing did.
    #[must_use]
    pub fn of(pattern: &str) -> Option<Self> {
        let longest = pattern.split(|c| c != '*').map(str::len).max()?;
        longest.checked_sub(NO_STATE).map(Self::from_bits)
    }

    /// Whether they include an index that is `closed` or open.
    #[must_use]
    pub fn include(self, closed: bool) -> bool {
        if closed { self.closed } else { self.open }
    }

    fn bits(self) -> usize {
        usize::from(self.open) + 2 * usize::from(self.closed) + 4 * usize::from(self.hidden)
    }

    fn from_bits(bits: usize) -> Self {
        Self {
            open: bits & 1 != 0,
            closed: bits & 2 != 0,
            hidden: bits & 4 != 0,
        }
    }
}

/// `expr` with wildcards that reach hidden indices too, unless [`States::mark`] says already what they reach.
#[must_use]
pub fn with_hidden(expr: &str) -> String {
    if States::of(expr).is_some() {
        return expr.to_owned();
    }
    with_stars(expr, HIDDEN_TOO)
}

/// Whether [`with_hidden`] wrote `pattern`.
pub(super) fn reaches_hidden(pattern: &str) -> bool {
    pattern.contains(HIDDEN_TOO)
}

/// The part of an expression as the client sent it, for a message: without the marks of this module.
#[must_use]
pub fn as_sent(part: &str) -> String {
    if part == "_all" {
        return part.to_owned();
    }
    with_stars(part, "*")
}

/// `expr` with `stars` for each run of stars, or for `_all`.
fn with_stars(expr: &str, stars: &str) -> String {
    if expr == "_all" {
        return stars.to_owned();
    }
    let mut out = String::with_capacity(expr.len() + stars.len());
    let mut in_run = false;
    for c in expr.chars() {
        if c != '*' {
            out.push(c);
        } else if !in_run {
            out.push_str(stars);
        }
        in_run = c == '*';
    }
    out
}

#[cfg(test)]
mod tests;
