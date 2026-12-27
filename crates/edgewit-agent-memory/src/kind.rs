//! The four kinds of memory.

use std::fmt;

use edgewit_ml::Refusal;

/// What a memory is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// A conversation.
    Sessions,
    /// What was said in it, or data of an agent.
    Working,
    /// A fact that a model found.
    LongTerm,
    /// What changed about the facts.
    History,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Sessions, Self::Working, Self::LongTerm, Self::History];

    /// Its name in the API and in the names of the indices.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Sessions => "sessions",
            Self::Working => "working",
            Self::LongTerm => "long-term",
            Self::History => "history",
        }
    }

    /// The kind called `name`, if there is one.
    pub(crate) fn find(name: &str) -> Option<Self> {
        let mut all = Self::ALL.into_iter();
        all.find(|kind| kind.name().eq_ignore_ascii_case(name))
    }

    /// The kind called `name`.
    ///
    /// # Errors
    ///
    /// There is none.
    pub fn parse(name: &str) -> Result<Self, Refusal> {
        Self::find(name).ok_or_else(|| {
            let all = Self::ALL.map(Self::name).join(", ");
            Refusal::bad(format!(
                "Invalid memory type: {name}. Must be one of: {all}"
            ))
        })
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
