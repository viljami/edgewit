//! Java's `Character.toLowerCase` and `toUpperCase` of one UTF-16 unit, and what case a word is in.

/// How a word is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// `WORD`
    Upper,
    /// `Word`
    Title,
    /// `WoRd`, `wOrd`
    Mixed,
    /// `word`, `42`, `-`
    Other,
}

impl Case {
    pub fn of(word: &[u16]) -> Self {
        let Some((first, rest)) = word.split_first() else {
            return Self::Other;
        };
        let upper = rest.iter().any(|unit| is_upper(*unit));
        let lower = rest.iter().any(|unit| is_lower(*unit));
        match (upper, lower) {
            (true, true) => Self::Mixed,
            (true, false) if is_lower(*first) => Self::Mixed,
            (true, false) => Self::Upper,
            (false, true) if is_upper(*first) => Self::Title,
            (false, false) if is_upper(*first) => Self::Upper,
            (false, _) => Self::Other,
        }
    }
}

pub fn is_upper(unit: u16) -> bool {
    letter(unit).is_some_and(char::is_uppercase)
}

/// Whether it is a small letter that has a large one.
fn is_lower(unit: u16) -> bool {
    is_small(unit) && upper(unit) != unit
}

/// Java's `Character.isLowerCase`.
pub fn is_small(unit: u16) -> bool {
    letter(unit).is_some_and(char::is_lowercase)
}

pub fn upper(unit: u16) -> u16 {
    letter(unit)
        .and_then(|letter| only(letter.to_uppercase()))
        .unwrap_or(unit)
}

pub fn lower(unit: u16) -> u16 {
    // The one letter whose small form is two characters in Unicode's full rules.
    if unit == DOTTED_I {
        return 0x69;
    }
    letter(unit)
        .and_then(|letter| only(letter.to_lowercase()))
        .unwrap_or(unit)
}

/// `İ`
pub const DOTTED_I: u16 = 0x130;

fn letter(unit: u16) -> Option<char> {
    char::from_u32(unit.into())
}

/// The one UTF-16 unit of `letters`.
fn only(mut letters: impl Iterator<Item = char>) -> Option<u16> {
    let first = u16::try_from(u32::from(letters.next()?)).ok()?;
    letters.next().is_none().then_some(first)
}

pub fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[cfg(test)]
mod tests;
