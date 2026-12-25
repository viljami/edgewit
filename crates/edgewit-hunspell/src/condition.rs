//! The condition of an affix rule: how the word ends or begins that takes the affix, such as `[^aeiou]y`.

use crate::{affixes::Kind, case::units};

/// What the part of a word without the affix must be like. What a rule strips is not in that part: it is compared when
/// the rule is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    Always,
    Never,
    /// These letters are at the end of the part for a suffix, and at the start for a prefix.
    Letters(Vec<Letter>),
}

/// One letter of a condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Letter {
    Any,
    Is(u16),
    /// `[abc]`, or with `not` `[^abc]`.
    Among {
        letters: Vec<u16>,
        not: bool,
    },
}

impl Letter {
    fn matches(&self, unit: u16) -> bool {
        match self {
            Self::Any => true,
            Self::Is(letter) => *letter == unit,
            Self::Among { letters, not } => letters.contains(&unit) != *not,
        }
    }
}

impl Condition {
    /// The condition of a rule that strips `strip` from the word before it adds the affix.
    pub fn read(kind: Kind, strip: &[u16], text: &str) -> Self {
        if text == "." {
            return Self::Always;
        }
        let mut letters = letters(text);
        // The letters that the rule strips are the last of the condition for a suffix, and the first for a prefix.
        let kept = letters.len().saturating_sub(strip.len());
        let stripped = match kind {
            Kind::Suffix => letters.split_off(kept),
            Kind::Prefix => {
                let rest = letters.split_off(letters.len() - kept);
                std::mem::replace(&mut letters, rest)
            }
        };
        // A condition shorter than what is stripped is about the letters next to the affix, but Lucene compares a pattern
        // with those farthest from it.
        let is_pattern = text.contains(['[', '.', '-']);
        let compared = if (kind == Kind::Suffix) == is_pattern {
            &strip[..stripped.len()]
        } else {
            &strip[strip.len() - stripped.len()..]
        };
        if !all_match(&stripped, compared) {
            Self::Never
        } else if letters.is_empty() {
            Self::Always
        } else {
            Self::Letters(letters)
        }
    }

    /// Whether `part`, a word without the affix, takes it.
    pub fn accepts(&self, kind: Kind, part: &[u16]) -> bool {
        match self {
            Self::Always => true,
            Self::Never => false,
            Self::Letters(letters) => {
                let Some(rest) = part.len().checked_sub(letters.len()) else {
                    return false;
                };
                let compared = match kind {
                    Kind::Suffix => &part[rest..],
                    Kind::Prefix => &part[..letters.len()],
                };
                all_match(letters, compared)
            }
        }
    }
}

fn all_match(letters: &[Letter], units: &[u16]) -> bool {
    letters
        .iter()
        .zip(units)
        .all(|(letter, unit)| letter.matches(*unit))
}

/// A `[` without a `]` goes on to the end, as some dictionaries have it.
fn letters(text: &str) -> Vec<Letter> {
    let mut letters = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        rest = &rest[first.len_utf8()..];
        match first {
            '.' => letters.push(Letter::Any),
            '[' => {
                let (group, after) = rest.split_once(']').unwrap_or((rest, ""));
                rest = after;
                let listed = group.strip_prefix('^');
                letters.push(Letter::Among {
                    letters: units(listed.unwrap_or(group)),
                    not: listed.is_some(),
                });
            }
            _ => letters.extend(
                units(first.encode_utf8(&mut [0; 4]))
                    .into_iter()
                    .map(Letter::Is),
            ),
        }
    }
    letters
}
