//! Galician, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software Foundation. The rules are in
//! `galician.txt`.

use std::sync::LazyLock;

use super::rslp::{Step, steps};

/// Plural, unification, adverb, augmentative, noun, verb and vowel.
static STEPS: LazyLock<Vec<Step>> = LazyLock::new(|| steps(include_str!("galician.txt")));

pub fn stem(word: &str) -> String {
    let mut word: Vec<char> = word.chars().collect();
    if let [plural, unification, adverb, augmentative, noun, verb, vowel] = STEPS.as_slice() {
        plural.apply(&mut word);
        unification.apply(&mut word);
        adverb.apply(&mut word);
        while augmentative.apply(&mut word) {}
        if !noun.apply(&mut word) {
            verb.apply(&mut word);
        }
        vowel.apply(&mut word);
    }
    word.into_iter().map(without_accent).collect()
}

/// Only the plural of a noun is undone.
pub fn minimal(word: &str) -> String {
    super::rslp::first_step(&STEPS, word)
}

fn without_accent(c: char) -> char {
    match c {
        'á' => 'a',
        'é' | 'ê' => 'e',
        'í' => 'i',
        'ó' => 'o',
        'ú' => 'u',
        _ => c,
    }
}
