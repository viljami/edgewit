//! Light stemmers for Bulgarian and Czech, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software Foundation.

use super::rules::{Rule, apply};

const BULGARIAN_ARTICLES: &[Rule] = &[
    (6, "ият", ""),
    (5, "ът", ""),
    (5, "то", ""),
    (5, "те", ""),
    (5, "та", ""),
    (5, "ия", ""),
    (4, "ят", ""),
];

const BULGARIAN_PLURALS: &[Rule] = &[
    (6, "овци", "о"),
    (6, "ове", ""),
    (6, "еве", "й"),
    (5, "ища", ""),
    (5, "та", ""),
    (5, "ци", "к"),
    (5, "зи", "г"),
];

pub fn bulgarian(word: &str) -> String {
    let mut word: Vec<char> = word.chars().collect();
    if word.len() < 4 {
        return word.into_iter().collect();
    }
    if apply(&mut word, &[(5, "ища", "")]) {
        return word.into_iter().collect();
    }
    apply(&mut word, BULGARIAN_ARTICLES);
    if !apply(&mut word, BULGARIAN_PLURALS) {
        match word[..] {
            [_, _, _, .., 'е', consonant, 'и'] => {
                word.truncate(word.len() - 3);
                word.extend(['я', consonant]);
            }
            _ => {
                apply(&mut word, &[(4, "си", "х"), (4, "и", "")]);
            }
        }
    }
    if word.len() > 3 {
        apply(&mut word, &[(0, "я", "")]);
        apply(&mut word, &[(0, "а", ""), (0, "о", ""), (0, "е", "")]);
    }
    apply(&mut word, &[(4, "ен", "н")]);
    if let [_, _, _, _, .., 'ъ', _] = word[..] {
        word.remove(word.len() - 2);
    }
    word.into_iter().collect()
}

const CZECH_CASES: &[Rule] = &[
    (7, "atech", ""),
    (6, "ětem", ""),
    (6, "etem", ""),
    (6, "atům", ""),
    (5, "ech", ""),
    (5, "ich", ""),
    (5, "ích", ""),
    (5, "ého", ""),
    (5, "ěmi", ""),
    (5, "emi", ""),
    (5, "ému", ""),
    (5, "ěte", ""),
    (5, "ete", ""),
    (5, "ěti", ""),
    (5, "eti", ""),
    (5, "ího", ""),
    (5, "iho", ""),
    (5, "ími", ""),
    (5, "ímu", ""),
    (5, "imu", ""),
    (5, "ách", ""),
    (5, "ata", ""),
    (5, "aty", ""),
    (5, "ých", ""),
    (5, "ama", ""),
    (5, "ami", ""),
    (5, "ové", ""),
    (5, "ovi", ""),
    (5, "ými", ""),
    (4, "em", ""),
    (4, "es", ""),
    (4, "ém", ""),
    (4, "ím", ""),
    (4, "ům", ""),
    (4, "at", ""),
    (4, "ám", ""),
    (4, "os", ""),
    (4, "us", ""),
    (4, "ým", ""),
    (4, "mi", ""),
    (4, "ou", ""),
    (3, "a", ""),
    (3, "e", ""),
    (3, "i", ""),
    (3, "o", ""),
    (3, "u", ""),
    (3, "ů", ""),
    (3, "y", ""),
    (3, "á", ""),
    (3, "é", ""),
    (3, "í", ""),
    (3, "ý", ""),
    (3, "ě", ""),
];

pub fn czech(word: &str) -> String {
    let mut word: Vec<char> = word.chars().collect();
    apply(&mut word, CZECH_CASES);
    apply(&mut word, &[(5, "ov", ""), (5, "in", ""), (5, "ův", "")]);
    let changed = apply(
        &mut word,
        &[
            (0, "čt", "ck"),
            (0, "št", "sk"),
            (0, "c", "k"),
            (0, "č", "k"),
            (0, "z", "h"),
            (0, "ž", "h"),
        ],
    );
    let length = word.len();
    match word[..] {
        [.., 'e', _] if !changed => {
            word.remove(length - 2);
        }
        [_, .., 'ů', _] if !changed => word[length - 2] = 'o',
        _ => {}
    }
    word.into_iter().collect()
}
