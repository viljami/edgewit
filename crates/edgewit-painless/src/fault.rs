//! What can go wrong with a script: it cannot be read, or it throws while it runs.

/// An error with the class of the Java exception that OpenSearch has for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    /// Where in the script, in bytes.
    pub at: Option<usize>,
    /// The class, such as `NullPointerException`.
    pub class: &'static str,
    /// Java's message, if it has one.
    pub why: Option<String>,
}

/// A script that cannot be read, because of what stands at `at`.
#[must_use]
pub fn compile(at: usize, why: impl Into<String>) -> Fault {
    Fault {
        at: Some(at),
        class: "IllegalArgumentException",
        why: Some(why.into()),
    }
}

/// A script that throws `class`.
#[must_use]
pub fn thrown(class: &'static str, why: impl Into<String>) -> Fault {
    Fault {
        at: None,
        class,
        why: Some(why.into()),
    }
}

impl Fault {
    /// The error at `at`, unless it already has a place.
    #[must_use]
    pub fn or_at(mut self, at: usize) -> Self {
        self.at.get_or_insert(at);
        self
    }
}

/// Why nothing is put into what it holds: OpenSearch finds out once the script is done, and Edgewit at once.
pub const HOLDS_ITSELF: &str = "Iterable object is self-referencing itself";

/// What Java throws when nothing is used as something.
#[must_use]
pub fn null() -> Fault {
    plain("NullPointerException")
}

/// A throw of `class` without a message.
#[must_use]
pub fn plain(class: &'static str) -> Fault {
    Fault {
        at: None,
        class,
        why: None,
    }
}
