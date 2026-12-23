//! Robert Krovetz's stemmer for English, as Lucene 10.6 has it: see `LICENSE-KSTEM`. It cuts an ending only for a word that it
//! knows, so a stem is nearly always a word.

mod endings;
mod inflections;

use std::{collections::HashMap, ops::ControlFlow, sync::LazyLock};

use self::{
    endings::{able, al, er, ic, ion, ism, ity, ive, ize, ly, ment, nce, ncy, ness},
    inflections::{ed, ing, plural},
};

/// What a word of the list is.
#[derive(Clone, Copy, PartialEq)]
enum Entry {
    /// Its own stem.
    Stem,
    /// Its own stem, but `-ed` and `-ing` are not taken for an ending of it.
    Exception,
    /// A form of this word.
    Form(&'static str),
}

static WORDS: LazyLock<HashMap<&str, Entry>> = LazyLock::new(|| {
    let lines = include_str!("kstem.txt").lines();
    lines
        .filter(|line| !line.starts_with('#'))
        .map(|line| match line.split_once(' ') {
            None => (line, Entry::Stem),
            Some((word, "!")) => (word, Entry::Exception),
            Some((word, stem)) => (word, Entry::Form(stem)),
        })
        .collect()
});

/// A word that the list has, which ends the search, or one for the next rule.
type Step = ControlFlow<String, String>;

/// Rules in their order. Each has an ending, or leaves the word as it is.
const RULES: [fn(&str) -> Step; 17] = [
    plural, ed, ing, ity, ness, ion, er, ly, al, ive, ize, ment, able, ism, ic, ncy, nce,
];

pub fn stem(word: &str) -> String {
    if let Some(entry) = WORDS.get(word) {
        return match entry {
            Entry::Form(stem) => (*stem).to_owned(),
            _ => word.to_owned(),
        };
    }
    if !(3..50).contains(&word.len()) || !word.bytes().all(|c| c.is_ascii_lowercase()) {
        return word.to_owned();
    }
    let stem = RULES
        .iter()
        .try_fold(word.to_owned(), |word, rule| rule(&word));
    match stem {
        ControlFlow::Continue(word) => word,
        ControlFlow::Break(word) => match WORDS.get(word.as_str()) {
            Some(Entry::Form(stem)) => (*stem).to_owned(),
            _ => word,
        },
    }
}

fn is_known(word: &str) -> bool {
    WORDS.contains_key(word)
}

/// The first of `words` that the list has, or else `otherwise` for the next rule.
fn first_known<const N: usize>(words: [String; N], otherwise: impl Into<String>) -> Step {
    words
        .into_iter()
        .find(|word| is_known(word))
        .map_or_else(|| Step::Continue(otherwise.into()), Step::Break)
}

/// `word`, which may be in the list.
fn looked_up(word: String) -> Step {
    if is_known(&word) {
        Step::Break(word)
    } else {
        Step::Continue(word)
    }
}

/// `word` without `ending`, when something is left.
fn before<'a>(word: &'a str, ending: &str) -> Option<&'a str> {
    word.strip_suffix(ending).filter(|stem| !stem.is_empty())
}

/// `word` without its last letter.
fn shorter(word: &str) -> &str {
    word.get(..word.len().saturating_sub(1)).unwrap_or_default()
}

/// `word` with one of the two equal consonants at its end; `None` when it has none.
fn undoubled(word: &str) -> Option<&str> {
    let start = shorter(word);
    let is_double = !start.is_empty() && start.as_bytes().last() == word.as_bytes().last();
    (is_double && ends_in_consonant(word)).then_some(start)
}

/// Whether the last letter of `word` is a consonant. `y` is one at the start and after a vowel.
fn ends_in_consonant(word: &str) -> bool {
    match word.as_bytes().last() {
        None | Some(b'a' | b'e' | b'i' | b'o' | b'u') => false,
        Some(b'y') => word.len() == 1 || !ends_in_consonant(shorter(word)),
        Some(_) => true,
    }
}

fn has_vowel(word: &str) -> bool {
    (1..=word.len()).any(|end| !ends_in_consonant(&word[..end]))
}
