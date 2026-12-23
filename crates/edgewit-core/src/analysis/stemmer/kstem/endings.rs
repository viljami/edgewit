//! The endings that make one word of another, such as `-ness`.

use super::{Step, before, first_known, looked_up, shorter, undoubled};

pub fn ity(word: &str) -> Step {
    let Some(stem) = before(word, "ity") else {
        return Step::Continue(word.to_owned());
    };
    let with_e = format!("{stem}e");
    let known = first_known([stem.to_owned(), with_e.clone()], stem);
    if known.is_break() {
        return known;
    }
    if let Some(start) = stem.strip_suffix("il") {
        looked_up(format!("{start}le"))
    } else if stem.ends_with("iv") {
        Step::Continue(with_e)
    } else {
        known
    }
}

pub fn ness(word: &str) -> Step {
    match before(word, "ness") {
        Some(stem) => looked_up(match stem.strip_suffix('i') {
            Some(start) => format!("{start}y"),
            None => stem.to_owned(),
        }),
        None => Step::Continue(word.to_owned()),
    }
}

/// `-ion`, and what may stand before it.
pub fn ion(word: &str) -> Step {
    let Some(stem) = before(word, "ion") else {
        return Step::Continue(word.to_owned());
    };
    if let Some(start) = before(word, "ization") {
        return looked_up(format!("{start}ize"));
    }
    if let Some(start) = before(word, "ition") {
        first_known([format!("{start}e")], word)?;
    } else if let Some(start) = before(word, "ation") {
        first_known(
            [format!("{start}ate"), format!("{start}e"), start.to_owned()],
            word,
        )?;
    }
    if let Some(start) = before(word, "ication") {
        first_known([format!("{start}y")], word)?;
    }
    first_known([format!("{stem}e"), stem.to_owned()], word)
}

/// `-er` and `-or`.
pub fn er(word: &str) -> Step {
    if let Some(start) = before(word, "izer") {
        return looked_up(format!("{start}ize"));
    }
    let Some(stem) = before(word, "er").or_else(|| before(word, "or")) else {
        return Step::Continue(word.to_owned());
    };
    if let Some(single) = undoubled(stem) {
        first_known([single.to_owned()], word)?;
    }
    let mut without_r = shorter(word).to_owned();
    if let Some(start) = stem.strip_suffix('i') {
        first_known([format!("{start}y")], word)?;
        without_r = format!("{stem}e");
    } else if let Some(start) = stem.strip_suffix('e') {
        first_known([start.to_owned()], word)?;
    }
    first_known([without_r, stem.to_owned(), format!("{stem}e")], word)
}

pub fn ly(word: &str) -> Step {
    let Some(stem) = before(word, "ly") else {
        return Step::Continue(word.to_owned());
    };
    let with_le = format!("{stem}le");
    first_known([with_le.clone(), stem.to_owned()], stem)?;
    if stem.ends_with("ab") {
        return Step::Continue(with_le);
    }
    match stem.strip_suffix('i') {
        Some(start) => first_known([format!("{start}y")], stem),
        None => Step::Continue(stem.to_owned()),
    }
}

pub fn al(word: &str) -> Step {
    let Some(stem) = before(word, "al").filter(|stem| stem.len() > 1) else {
        return Step::Continue(word.to_owned());
    };
    first_known([stem.to_owned()], word)?;
    if let Some(single) = undoubled(stem) {
        first_known([single.to_owned()], word)?;
    }
    first_known([format!("{stem}e"), format!("{stem}um")], word)?;
    if let Some(start) = stem.strip_suffix("ic") {
        first_known([start.to_owned(), format!("{start}y")], stem)
    } else if let Some(start) = stem.strip_suffix('i') {
        first_known([start.to_owned()], word)
    } else {
        Step::Continue(word.to_owned())
    }
}

pub fn ive(word: &str) -> Step {
    let Some(stem) = before(word, "ive") else {
        return Step::Continue(word.to_owned());
    };
    first_known([stem.to_owned(), format!("{stem}e")], word)?;
    if let Some(start) = stem.strip_suffix("at") {
        first_known([format!("{start}e"), start.to_owned()], word)?;
    }
    first_known([format!("{stem}ion")], word)
}

pub fn ize(word: &str) -> Step {
    let Some(stem) = before(word, "ize") else {
        return Step::Continue(word.to_owned());
    };
    first_known([stem.to_owned()], word)?;
    if let Some(single) = undoubled(stem) {
        first_known([single.to_owned()], word)?;
    }
    first_known([format!("{stem}e")], word)
}

pub fn ment(word: &str) -> Step {
    match before(word, "ment") {
        Some(stem) => first_known([stem.to_owned()], word),
        None => Step::Continue(word.to_owned()),
    }
}

/// `-able` and `-ible`.
pub fn able(word: &str) -> Step {
    let Some(stem) = word
        .strip_suffix("able")
        .or_else(|| word.strip_suffix("ible"))
    else {
        return Step::Continue(word.to_owned());
    };
    first_known([stem.to_owned()], word)?;
    if let Some(single) = undoubled(stem) {
        first_known([single.to_owned()], word)?;
    }
    first_known([format!("{stem}e"), format!("{stem}ate")], word)
}

pub fn ism(word: &str) -> Step {
    match before(word, "ism") {
        Some(stem) => looked_up(stem.to_owned()),
        None => Step::Continue(word.to_owned()),
    }
}

/// The one ending that may become longer: `canonic` is of `canonical`.
pub fn ic(word: &str) -> Step {
    match before(word, "ic") {
        Some(stem) => first_known(
            [
                format!("{word}al"),
                format!("{stem}y"),
                format!("{stem}e"),
                stem.to_owned(),
            ],
            word,
        ),
        None => Step::Continue(word.to_owned()),
    }
}

/// `-ency` and `-ancy`, of a word in `-ent` or `-ant`.
pub fn ncy(word: &str) -> Step {
    match before(word, "ncy").filter(|stem| stem.ends_with(['e', 'a'])) {
        Some(stem) => first_known(
            [format!("{stem}nt"), format!("{stem}nce")],
            format!("{stem}nce"),
        ),
        None => Step::Continue(word.to_owned()),
    }
}

/// `-ence` and `-ance`, of a verb.
pub fn nce(word: &str) -> Step {
    match before(word, "ence").or_else(|| before(word, "ance")) {
        Some(stem) => first_known([format!("{stem}e"), stem.to_owned()], word),
        None => Step::Continue(word.to_owned()),
    }
}
