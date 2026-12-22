//! Light stemmers for Arabic, Persian and Sorani Kurdish, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software Foundation.

use super::rules::{Rule, apply};

/// The conjunction `و` alone, which needs three letters after it, comes last.
const ARABIC_PREFIXES: [&str; 7] = ["ال", "وال", "بال", "كال", "فال", "لل", "و"];

const ARABIC_SUFFIXES: &[Rule] = &[
    (3, "ها", ""),
    (3, "ان", ""),
    (3, "ات", ""),
    (3, "ون", ""),
    (3, "ين", ""),
    (3, "يه", ""),
    (3, "ية", ""),
    (2, "ه", ""),
    (2, "ة", ""),
    (2, "ي", ""),
];

pub fn arabic(word: &str) -> String {
    let length = word.chars().count();
    let stem = ARABIC_PREFIXES
        .iter()
        .filter(|prefix| length >= prefix.chars().count().max(2) + 2)
        .find_map(|prefix| word.strip_prefix(prefix))
        .unwrap_or(word);
    each(ARABIC_SUFFIXES, stem)
}

const PERSIAN_SUFFIXES: &[Rule] = &[
    (3, "ات", ""),
    (3, "ان", ""),
    (5, "ترين", ""),
    (3, "تر", ""),
    (3, "يي", ""),
    (2, "ي", ""),
    (3, "ها", ""),
    (2, "\u{200C}", ""),
];

pub fn persian(word: &str) -> String {
    each(PERSIAN_SUFFIXES, word)
}

/// `word` after every one of `rules` in turn.
fn each(rules: &[Rule], word: &str) -> String {
    let mut word = word.chars().collect();
    for rule in rules.chunks(1) {
        apply(&mut word, rule);
    }
    word.into_iter().collect()
}

const SORANI_POSTPOSITIONS: &[Rule] = &[(5, "دا", ""), (4, "نا", "ن"), (6, "ەوە", "")];

const SORANI_POSSESSIVES: &[Rule] = &[(6, "مان", ""), (6, "یان", ""), (6, "تان", "")];

const SORANI_ARTICLES: &[Rule] = &[
    (6, "ێکی", ""),
    (7, "یەکی", ""),
    (5, "ێک", ""),
    (6, "یەک", ""),
    (6, "ەکە", ""),
    (5, "کە", ""),
    (7, "ەکان", ""),
    (6, "کان", ""),
    (7, "یانی", ""),
    (6, "انی", ""),
    (6, "یان", ""),
    (5, "ان", ""),
    (7, "یانە", ""),
    (6, "انە", ""),
    (5, "ایە", "ا"),
    (5, "ەیە", "ە"),
    (4, "ە", ""),
    (4, "ی", ""),
];

pub fn sorani(word: &str) -> String {
    let mut word = word.chars().collect();
    apply(&mut word, SORANI_POSTPOSITIONS);
    apply(&mut word, SORANI_POSSESSIVES);
    apply(&mut word, SORANI_ARTICLES);
    word.into_iter().collect()
}
