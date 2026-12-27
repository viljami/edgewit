//! Which characters are punctuation, accents or control characters.

use std::sync::LazyLock;

use regex_syntax::hir::{Class, HirKind};

/// A set of characters.
#[derive(Debug)]
pub struct Set(Vec<(char, char)>);

impl Set {
    /// The characters that the regular expression `class` stands for.
    fn new(class: &str) -> Self {
        let parsed = regex_syntax::parse(class).map(regex_syntax::hir::Hir::into_kind);
        match parsed {
            Ok(HirKind::Class(Class::Unicode(set))) => Self(
                set.ranges()
                    .iter()
                    .map(|range| (range.start(), range.end()))
                    .collect(),
            ),
            _ => Self(Vec::new()),
        }
    }

    /// Whether `char` is one of them.
    #[must_use]
    pub fn has(&self, char: char) -> bool {
        let after = self.0.partition_point(|(start, _)| *start <= char);
        after > 0 && char <= self.0[after - 1].1
    }
}

/// Punctuation of any language.
static PUNCTUATION: LazyLock<Set> = LazyLock::new(|| Set::new(r"\p{P}"));

/// Accents that a letter before them carries, and that take no room.
pub static ACCENTS: LazyLock<Set> = LazyLock::new(|| Set::new(r"\p{Mn}"));

/// All marks that belong to the letter before them.
pub static MARKS: LazyLock<Set> = LazyLock::new(|| Set::new(r"\p{M}"));

/// What is no text: control, format and private characters.
pub static CONTROL: LazyLock<Set> = LazyLock::new(|| Set::new(r"[\p{Cc}\p{Cf}\p{Co}]"));

/// Whether BERT cuts a word at `char`.
#[must_use]
pub fn is_punctuation(char: char) -> bool {
    char.is_ascii_punctuation() || PUNCTUATION.has(char)
}

/// Whether `char` is an ideograph, which BERT takes as a word of its own.
#[must_use]
pub fn is_ideograph(char: char) -> bool {
    matches!(char,
        '\u{4e00}'..='\u{9fff}'
        | '\u{3400}'..='\u{4dbf}'
        | '\u{20000}'..='\u{2a6df}'
        | '\u{2a700}'..='\u{2b73f}'
        | '\u{2b740}'..='\u{2b81f}'
        | '\u{2b920}'..='\u{2ceaf}'
        | '\u{f900}'..='\u{faff}'
        | '\u{2f800}'..='\u{2fa1f}')
}

#[cfg(test)]
mod tests;
