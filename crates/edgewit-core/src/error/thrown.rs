use std::sync::{Mutex, PoisonError};

/// A Java exception that a script threw, by its number in the list of those thrown so far: a name in an error kind
/// would make every error larger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thrown(u16);

/// The error types thrown so far. A script can only throw the classes that the language has, so this stays small.
static NAMES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

impl Thrown {
    /// The exception of a Java class: `NullPointerException` is `null_pointer_exception`.
    #[must_use]
    pub fn of(class: &str) -> Self {
        let mut name = String::new();
        for letter in class.chars() {
            if letter.is_ascii_uppercase() && !name.is_empty() {
                name.push('_');
            }
            name.push(letter.to_ascii_lowercase());
        }
        let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
        let at = names.iter().position(|known| *known == name);
        let at = at.unwrap_or_else(|| {
            names.push(name.leak());
            names.len() - 1
        });
        Self(u16::try_from(at).unwrap_or(u16::MAX))
    }

    /// The error type that OpenSearch shows.
    #[must_use]
    pub fn name(self) -> &'static str {
        let names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
        names
            .get(usize::from(self.0))
            .copied()
            .unwrap_or("exception")
    }
}
