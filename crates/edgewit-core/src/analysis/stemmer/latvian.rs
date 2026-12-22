//! A light stemmer for Latvian, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software Foundation.

use super::rules::{Rule, apply};

/// An ending, the vowels that a word must have more than, and whether it may have softened the consonant before it.
const ENDINGS: [(&str, usize, bool); 38] = [
    ("ajiem", 3, false),
    ("ajai", 3, false),
    ("ajam", 2, false),
    ("ajām", 2, false),
    ("ajos", 2, false),
    ("ajās", 2, false),
    ("iem", 2, true),
    ("ajā", 2, false),
    ("ais", 2, false),
    ("ai", 2, false),
    ("ei", 2, false),
    ("ām", 1, false),
    ("am", 1, false),
    ("ēm", 1, false),
    ("īm", 1, false),
    ("im", 1, false),
    ("um", 1, false),
    ("us", 1, true),
    ("as", 1, false),
    ("ās", 1, false),
    ("es", 1, false),
    ("os", 1, true),
    ("ij", 1, false),
    ("īs", 1, false),
    ("ēs", 1, false),
    ("is", 1, false),
    ("ie", 1, false),
    ("u", 1, true),
    ("a", 1, true),
    ("i", 1, true),
    ("e", 1, false),
    ("ā", 1, false),
    ("ē", 1, false),
    ("ī", 1, false),
    ("ū", 1, false),
    ("o", 1, false),
    ("s", 0, false),
    ("š", 0, false),
];

/// Consonants as they are without the softening.
const HARDENED: &[Rule] = &[
    (0, "pj", "p"),
    (0, "bj", "b"),
    (0, "mj", "m"),
    (0, "vj", "v"),
    (0, "šņ", "sn"),
    (0, "žņ", "zn"),
    (0, "šļ", "sl"),
    (0, "žļ", "zl"),
    (0, "ļņ", "ln"),
    (0, "ļļ", "ll"),
    (0, "č", "c"),
    (0, "ļ", "l"),
    (0, "ņ", "n"),
];

pub fn stem(word: &str) -> String {
    let vowels = word.chars().filter(|c| "aeiouāīēū".contains(*c)).count();
    let length = word.chars().count();
    let Some((stem, ending, softens)) = ENDINGS
        .iter()
        .filter(|(ending, least, _)| vowels > *least && length >= ending.chars().count() + 3)
        .find_map(|(ending, _, softens)| Some((word.strip_suffix(ending)?, ending, softens)))
    else {
        return word.to_owned();
    };
    let mut stem: Vec<char> = stem.chars().collect();
    if *softens {
        let plural =
            ending.starts_with('u') && apply(&mut stem, &[(0, "kš", "kst"), (0, "ņņ", "nn")]);
        if !plural {
            apply(&mut stem, HARDENED);
        }
    }
    stem.into_iter().collect()
}
