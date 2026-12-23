//! Stemmers that undo plurals and little more, for English, French, German and Norwegian, as Lucene 10.6 and OpenSearch 3.10.1 have them: the French
//! and the German one are Jacques Savoy's, under the BSD licence in `LICENSE` beside this file, the others are under the
//! Apache licence 2.0, copyright The Apache Software Foundation and the OpenSearch contributors.

use super::{
    northern::without_s_then,
    rules::{Endings, apply, is_letter, strip},
};

pub fn english(word: &str) -> String {
    let Some(start) = word.strip_suffix('s').filter(|_| word.chars().count() > 2) else {
        return word.to_owned();
    };
    if let Some(stem) = start.strip_suffix("ie")
        && !stem.is_empty()
        && !stem.ends_with(['a', 'e'])
    {
        return format!("{stem}y");
    }
    let is_kept = start.ends_with(['u', 's'])
        || ["ie", "ae", "oe", "ee"]
            .iter()
            .any(|end| start.ends_with(end));
    if is_kept { word } else { start }.to_owned()
}

/// The words in `-oes` and `-ches` that keep the `e`, whatever stands before them.
const KEEP_E: [&str; 13] = [
    "shoes",
    "canoes",
    "oboes",
    "cliches",
    "avalanches",
    "mustaches",
    "moustaches",
    "quiches",
    "headaches",
    "heartaches",
    "porsches",
    "tranches",
    "caches",
];

/// OpenSearch's own stemmer: `boxes` is of `box`, and `ties` of `tie`.
pub fn english_plural(word: &str) -> String {
    let length = word.chars().count();
    let Some(start) = word.strip_suffix('s').filter(|_| length > 2) else {
        return word.to_owned();
    };
    if start.ends_with(['u', 's']) {
        return word.to_owned();
    }
    if let Some(stem) = start.strip_suffix("ie").filter(|_| length > 4) {
        return format!("{stem}y");
    }
    let is_long = length > 4
        && ["xe", "she", "sse", "che"]
            .iter()
            .any(|end| start.ends_with(end));
    // The end of a word that keeps its `e` keeps it too: `hoes`.
    let keeps_e = || {
        KEEP_E
            .iter()
            .any(|keep| word.ends_with(keep) || keep.ends_with(word))
    };
    match start.strip_suffix('e') {
        Some(stem) if (is_long || length > 3 && start.ends_with("oe")) && !keeps_e() => stem,
        _ => start,
    }
    .to_owned()
}

pub fn french(word: &str) -> String {
    let mut letters: Vec<char> = word.chars().collect();
    if letters.len() < 6 {
        return word.to_owned();
    }
    if !apply(&mut letters, &[(5, "aux", "al"), (5, "x", "")]) {
        for ending in ['s', 'r', 'e', 'é'] {
            letters.pop_if(|c| *c == ending);
        }
        if let [.., before, last] = letters[..]
            && before == last
            && is_letter(last)
        {
            letters.pop();
        }
    }
    letters.into_iter().collect()
}

pub fn german(word: &str) -> String {
    let mut letters: Vec<char> = word.chars().collect();
    if letters.len() < 5 {
        return word.to_owned();
    }
    for c in &mut letters {
        *c = match c {
            'ä' => 'a',
            'ö' => 'o',
            'ü' => 'u',
            _ => *c,
        };
    }
    strip(
        &mut letters,
        &[
            (6, &["nen"]),
            (5, &["en", "se", "es", "er"]),
            (4, &["n", "e", "s", "r"]),
        ],
    );
    letters.into_iter().collect()
}

const BOKMAAL: Endings = &[(5, &["ene"]), (4, &["er", "en", "et"]), (3, &["a", "e"])];

pub fn bokmaal(word: &str) -> String {
    without_s_then(word, BOKMAAL)
}

const NYNORSK: Endings = &[
    (5, &["ene", "ane"]),
    (4, &["er", "en", "et", "ar"]),
    (3, &["a", "e"]),
];

pub fn nynorsk(word: &str) -> String {
    without_s_then(word, NYNORSK)
}
