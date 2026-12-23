//! Portuguese by the RSLP algorithm, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software
//! Foundation. The rules are in `portuguese.txt`.

use std::sync::LazyLock;

use super::rslp::{Step, first_step, steps};

/// Plural, adverb, feminine, augmentative, noun, verb and vowel.
static STEPS: LazyLock<Vec<Step>> = LazyLock::new(|| steps(include_str!("portuguese.txt")));

pub fn stem(word: &str) -> String {
    let mut word: Vec<char> = word.chars().collect();
    if let [plural, adverb, feminine, augmentative, endings @ ..] = STEPS.as_slice() {
        for step in [plural, adverb, feminine, augmentative] {
            step.apply(&mut word);
        }
        // A noun, or else a verb, or else a vowel.
        let _ = endings.iter().any(|step| step.apply(&mut word));
    }
    word.into_iter().map(without_accent).collect()
}

/// Only the plural of a noun is undone.
pub fn minimal(word: &str) -> String {
    first_step(&STEPS, word)
}

fn without_accent(c: char) -> char {
    match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        'ý' | 'ÿ' => 'y',
        _ => c,
    }
}
