//! Stemmers made of rules about the end of a word.

use std::sync::LazyLock;

use crate::java_regex::JavaRegex;

/// A word must have more letters than the number; then the first text at its end becomes the second.
pub type Rule = (usize, &'static str, &'static str);

/// Follows the first of `rules` that fits `word`; whether one did.
pub fn apply(word: &mut Vec<char>, rules: &[Rule]) -> bool {
    for &(longer, ending, replacement) in rules {
        if let Some(stem) = without(word, longer, ending) {
            word.truncate(stem);
            word.extend(replacement.chars());
            return true;
        }
    }
    false
}

/// How many letters are before `ending` in a `word` of more than `longer` letters.
pub fn without(word: &[char], longer: usize, ending: &str) -> Option<usize> {
    let stem = word.len().checked_sub(ending.chars().count())?;
    (word.len() > longer && word[stem..].iter().copied().eq(ending.chars())).then_some(stem)
}

/// The endings that a word of more letters than the number loses.
pub type Endings = &'static [(usize, &'static [&'static str])];

/// Takes the first of `endings` that fits off `word`; whether one did.
pub fn strip(word: &mut Vec<char>, endings: Endings) -> bool {
    strip_after(word, endings, |_| true)
}

/// As [`strip`], for the endings that stand after a letter which `fits`.
pub fn strip_after(word: &mut Vec<char>, endings: Endings, fits: impl Fn(char) -> bool) -> bool {
    for &(longer, endings) in endings {
        for ending in endings {
            if let Some(stem) = without(word, longer, ending)
                && word[..stem].last().is_some_and(|&before| fits(before))
            {
                word.truncate(stem);
                return true;
            }
        }
    }
    false
}

pub fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
}

/// Java's `Character.isLetter`, which is no for the vowel signs of Indic scripts that Rust's `is_alphabetic` takes.
pub fn is_letter(c: char) -> bool {
    static LETTER: LazyLock<Option<JavaRegex>> =
        LazyLock::new(|| JavaRegex::native(r"^\p{L}").ok());
    let is_other = || {
        let letter = LETTER.as_ref();
        letter.is_some_and(|letter| letter.matches(c.encode_utf8(&mut [0; 4])))
    };
    c.is_ascii_alphabetic() || !c.is_ascii() && is_other()
}
