//! How much one text may grow to. A few settings make far more text than they are given: an `edge_ngram` of a long text
//! has every start of it, and a `pattern_replace` can write each letter a thousand times. Lucene reads tokens one at a time;
//! Edgewit holds them all, so it stops at a limit and refuses the text.

/// The bytes that the tokens and replacements of one text may take.
pub const MAX_BYTES: usize = 256 * 1024 * 1024;

/// What a token or a replacement takes besides its text.
const EACH: usize = 64;

/// What each byte of a changed text takes with its place in the text before ([`super::offsets`]).
pub const PLACED: usize = 25;

/// What is left of [`MAX_BYTES`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budget(usize);

impl Default for Budget {
    fn default() -> Self {
        Self(MAX_BYTES)
    }
}

impl Budget {
    /// Takes what a token or a replacement of `bytes` needs; `false` when that is no longer there.
    pub fn spend(&mut self, bytes: usize) -> bool {
        self.0 = self.0.saturating_sub(bytes.saturating_add(EACH));
        !self.is_spent()
    }

    #[must_use]
    pub fn is_spent(&self) -> bool {
        self.0 == 0
    }
}

/// What `count` tokens of `bytes` take.
#[must_use]
pub fn cost(count: usize, bytes: usize) -> usize {
    count.saturating_mul(bytes.saturating_add(EACH))
}

#[cfg(test)]
mod tests;
