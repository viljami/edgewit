//! Plurals, and the `-ed` and `-ing` of verbs.

use super::{
    Entry, Step, WORDS, before, ends_in_consonant, first_known, has_vowel, looked_up, shorter,
    undoubled,
};

pub fn plural(word: &str) -> Step {
    if let Some(stem) = before(word, "ies") {
        return first_known(
            [format!("{stem}ie"), format!("{stem}y")],
            format!("{stem}y"),
        );
    }
    if let Some(stem) = before(word, "es") {
        let with_e = format!("{stem}e");
        // `crosses` is of `cross`, though `crosse` is a word too.
        return if stem.len() > 1 && !stem.ends_with("ss") {
            first_known([with_e.clone(), stem.to_owned()], with_e)
        } else {
            first_known([stem.to_owned(), with_e.clone()], with_e)
        };
    }
    match word.strip_suffix('s') {
        Some(stem) if stem.len() > 2 && !stem.ends_with('s') && !stem.ends_with("ou") => {
            looked_up(stem.to_owned())
        }
        _ => Step::Continue(word.to_owned()),
    }
}

pub fn ed(word: &str) -> Step {
    if word.len() <= 4 {
        return Step::Continue(word.to_owned());
    }
    if let Some(stem) = before(word, "ied") {
        return first_known(
            [format!("{stem}ie"), format!("{stem}y")],
            format!("{stem}y"),
        );
    }
    let Some(stem) = before(word, "ed").filter(|stem| has_vowel(stem)) else {
        return Step::Continue(word.to_owned());
    };
    verb(stem, || {
        if word.starts_with("un") {
            word.to_owned()
        } else {
            format!("{stem}e")
        }
    })
}

pub fn ing(word: &str) -> Step {
    if word.len() <= 5 {
        return Step::Continue(word.to_owned());
    }
    let Some(stem) = before(word, "ing").filter(|stem| has_vowel(stem)) else {
        return Step::Continue(word.to_owned());
    };
    verb(stem, || {
        if stem.len() > 1 && ends_in_consonant(stem) && ends_in_consonant(shorter(stem)) {
            stem.to_owned()
        } else {
            format!("{stem}e")
        }
    })
}

/// The verb that `stem` is of: with an `-e`, as it is, or without its doubled consonant; or else the `default`.
fn verb(stem: &str, default: impl FnOnce() -> String) -> Step {
    let with_e = format!("{stem}e");
    if WORDS
        .get(with_e.as_str())
        .is_some_and(|entry| *entry != Entry::Exception)
    {
        return Step::Break(with_e);
    }
    match undoubled(stem) {
        Some(single) => first_known([stem.to_owned(), single.to_owned()], stem),
        None => first_known([stem.to_owned()], default()),
    }
}
