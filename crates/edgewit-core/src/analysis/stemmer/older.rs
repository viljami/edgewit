//! Snowball's stemmers for four languages as Lucene 10.6 has them. Those of `waken_snowball` have rules that are newer:
//! here a letter that such a rule looks for is hidden from it, or the rule's words are cut another way.

use waken_snowball::Algorithm;

use super::snowball;

/// Consonants that no word and no ending has.
const HIDDEN: char = '\u{E000}';
const HIDDEN_S: char = '\u{E001}';
const HIDDEN_X: char = '\u{E002}';
const HIDDEN_N: char = '\u{E003}';

/// Snowball's present stemmer cuts a word at its first apostrophe.
pub fn turkish(word: &str) -> String {
    let hidden = word.replace('\'', &HIDDEN.to_string());
    snowball(Algorithm::Turkish, &hidden).replace(HIDDEN, "'")
}

/// Snowball's present stemmer takes `l'` and its like off a word, knows the endings `-aise` and `-oux`, leaves words
/// such as `palais` and `mauvais`, and more of those that start with `ni`.
pub fn french(word: &str) -> String {
    let mut hidden = word.replace('\'', &HIDDEN.to_string());
    if let Some(start) = hidden.strip_suffix("oux") {
        hidden = format!("{start}ou{HIDDEN_X}");
    }
    for ending in ["aise", "aises"] {
        if let Some(start) = hidden.strip_suffix(ending) {
            hidden = format!("{start}ai{HIDDEN_S}{}", &ending[3..]);
        }
    }
    if let Some(rest) = hidden.strip_prefix("ni") {
        hidden = format!("{HIDDEN_N}i{rest}");
    }
    if let Some(start) = hidden.strip_suffix("ais")
        && ["al", "auv", "épl"].iter().any(|end| start.ends_with(end))
    {
        // `-ait` is an ending that goes wherever `-ais` did.
        let stem = snowball(Algorithm::French, &format!("{start}ait"));
        if !stem.ends_with("ait") {
            return shown(&stem);
        }
    }
    shown(&snowball(Algorithm::French, &hidden))
}

/// `stem` with the letters that were hidden.
fn shown(stem: &str) -> String {
    stem.replace(HIDDEN, "'")
        .replace(HIDDEN_S, "s")
        .replace(HIDDEN_X, "x")
        .replace(HIDDEN_N, "n")
}

/// Snowball's present stemmer also takes `-acion` and `-ucion` for the endings `-ación` and `-ución`.
pub fn spanish(word: &str) -> String {
    match word.strip_suffix("cion") {
        Some(start) => {
            snowball(Algorithm::Spanish, &format!("{start}cio{HIDDEN}")).replace(HIDDEN, "n")
        }
        None => snowball(Algorithm::Spanish, word),
    }
}

/// Snowball's present stemmer has the ending `-ogist`, makes `vie` of `vying`, and leaves more of the words that start with [`STARTS`].
pub fn english(word: &str) -> String {
    const STARTS: [&str; 7] = [
        "emerg", "evening", "inter", "later", "organ", "past", "univers",
    ];
    let bare = word.strip_suffix('\'').unwrap_or(word);
    let bare = bare.strip_suffix("'s").unwrap_or(bare);
    if let Some(start) = bare.strip_suffix("ying")
        && start.chars().count() == 1
        && !start.contains(['a', 'e', 'i', 'o', 'u', 'd', 'l', 't', '\''])
    {
        return format!("{start}y");
    }
    let hidden = word.replace("ogist", &format!("o{HIDDEN}ist"));
    if !STARTS.iter().any(|start| word.starts_with(start)) {
        return snowball(Algorithm::English, &hidden).replace(HIDDEN, "g");
    }
    // Another first letter of the same kind: the endings are cut as in any other word.
    let (first, rest) = hidden.split_at(1);
    let other = if matches!(first, "l" | "p") { "b" } else { "a" };
    let stem = snowball(Algorithm::English, &format!("{other}{rest}")).replace(HIDDEN, "g");
    format!("{first}{}", stem.get(1..).unwrap_or_default())
}
