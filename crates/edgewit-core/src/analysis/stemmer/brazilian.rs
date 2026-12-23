//! Brazilian Portuguese, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software Foundation.

use super::rules::is_letter;

/// Where an ending must stand.
#[derive(Clone, Copy)]
enum Region {
    /// After the first consonant that follows a vowel.
    First,
    /// The same, counted from the start of [`Region::First`].
    Second,
}

const ENDINGS: [(Region, &str, &str); 40] = [
    (Region::Second, "uciones", "u"),
    (Region::Second, "imentos", ""),
    (Region::Second, "amentos", ""),
    (Region::Second, "adores", ""),
    (Region::Second, "adoras", ""),
    (Region::Second, "logias", "logias"),
    (Region::Second, "encias", "ente"),
    (Region::First, "amente", ""),
    (Region::Second, "idades", ""),
    (Region::Second, "acoes", ""),
    (Region::Second, "imento", ""),
    (Region::Second, "amento", ""),
    (Region::Second, "adora", ""),
    (Region::Second, "ismos", ""),
    (Region::Second, "istas", ""),
    (Region::Second, "logia", "log"),
    (Region::Second, "ucion", "u"),
    (Region::Second, "encia", "ente"),
    (Region::Second, "mente", ""),
    (Region::Second, "idade", ""),
    (Region::Second, "acao", ""),
    (Region::Second, "ezas", ""),
    (Region::Second, "icos", ""),
    (Region::Second, "icas", ""),
    (Region::Second, "ismo", ""),
    (Region::Second, "avel", ""),
    (Region::Second, "ivel", ""),
    (Region::Second, "ista", ""),
    (Region::Second, "osos", ""),
    (Region::Second, "osas", ""),
    (Region::Second, "ador", ""),
    (Region::Second, "ivas", ""),
    (Region::Second, "ivos", ""),
    (Region::Second, "eza", ""),
    (Region::Second, "ico", ""),
    (Region::Second, "ica", ""),
    (Region::Second, "oso", ""),
    (Region::Second, "osa", ""),
    (Region::Second, "iva", ""),
    (Region::Second, "ivo", ""),
];

/// Verb endings, the longest first.
const VERB_ENDINGS: [&str; 110] = [
    "issemos", "essemos", "assemos", "ariamos", "eriamos", "iriamos", "iremos", "eremos", "aremos",
    "avamos", "iramos", "eramos", "aramos", "asseis", "esseis", "isseis", "arieis", "erieis",
    "irieis", "irmos", "iamos", "armos", "ermos", "areis", "ereis", "ireis", "asses", "esses",
    "isses", "astes", "assem", "essem", "issem", "ardes", "erdes", "irdes", "ariam", "eriam",
    "iriam", "arias", "erias", "irias", "estes", "istes", "aveis", "aria", "eria", "iria", "asse",
    "esse", "isse", "aste", "este", "iste", "arei", "erei", "irei", "aram", "eram", "iram", "avam",
    "arem", "erem", "irem", "ando", "endo", "indo", "arao", "erao", "irao", "adas", "idas", "aras",
    "eras", "iras", "avas", "ares", "eres", "ires", "ados", "idos", "amos", "emos", "imos", "ieis",
    "ada", "ida", "ara", "era", "ira", "iam", "ado", "ido", "ias", "ais", "eis", "ear", "ia", "ei",
    "am", "em", "ar", "er", "ir", "as", "es", "is", "eu", "iu", "ou",
];

pub fn stem(word: &str) -> String {
    const MARKS: [char; 8] = ['"', '\'', '-', ',', ';', '.', '?', '!'];
    let lower = word.to_lowercase();
    let mut plain = lower.strip_prefix(MARKS).unwrap_or(&lower);
    if plain.chars().nth(1).is_some() {
        plain = plain.strip_suffix(MARKS).unwrap_or(plain);
    }
    let plain: String = plain.chars().map(without_accent).collect();
    if !(3..30).contains(&plain.encode_utf16().count()) {
        return word.to_owned();
    }
    if !plain.chars().all(|c| is_letter(c) && c.len_utf16() == 1) {
        return plain;
    }
    let letters: Vec<char> = plain.chars().collect();
    let first = after_consonant(&letters);
    let second = first.and_then(after_consonant).unwrap_or_default();
    let first = first.unwrap_or_default();
    let verb = verb_region(&letters);

    let mut stem = plain.clone();
    let changed = replace_ending(&mut stem, first.len(), second.len(), verb.len())
        || remove_verb_ending(&mut stem, verb);
    if changed {
        if verb.ends_with(&['c', 'i']) {
            remove(&mut stem, 'i');
        }
    } else if verb.ends_with(&['o', 's']) {
        stem.truncate(stem.len() - 2);
    } else if let Some(vowel @ ('a' | 'i' | 'o')) = verb.last() {
        remove(&mut stem, *vowel);
    }
    if verb.ends_with(&['e']) {
        remove(&mut stem, 'e');
        if verb.ends_with(&['g', 'u', 'e']) {
            remove(&mut stem, 'u');
        } else if verb.ends_with(&['c', 'i', 'e']) {
            remove(&mut stem, 'i');
        }
    }
    stem
}

/// Replaces the first of [`ENDINGS`] that stands in its region; whether one does.
fn replace_ending(word: &mut String, first: usize, second: usize, verb: usize) -> bool {
    for (region, ending, replacement) in ENDINGS {
        let region = match region {
            Region::First => first,
            Region::Second => second,
        };
        if region >= ending.len() && word.ends_with(ending) {
            word.truncate(word.len() - ending.len());
            word.push_str(replacement);
            return true;
        }
    }
    for (ending, cut) in [("eiras", 2), ("eira", 1)] {
        if verb >= ending.len() - 1 && word.ends_with(ending) {
            word.truncate(word.len() - cut);
            return true;
        }
    }
    false
}

/// Removes the longest verb ending in `region`; whether there is one. Lucene finds `-ira` but leaves it.
fn remove_verb_ending(word: &mut String, region: &[char]) -> bool {
    let Some(ending) = VERB_ENDINGS
        .iter()
        .find(|ending| region.len() >= ending.len() && word.ends_with(*ending))
    else {
        return false;
    };
    if *ending != "ira" {
        word.truncate(word.len() - ending.len());
    }
    true
}

fn remove(word: &mut String, last: char) {
    if word.ends_with(last) {
        word.pop();
    }
}

/// What follows the first consonant after a vowel; none, if only the last letter could be either.
fn after_consonant(word: &[char]) -> Option<&[char]> {
    let last = word.len().checked_sub(1)?;
    let vowel = word[..last].iter().position(|c| is_vowel(*c))?;
    let consonant = vowel + word[vowel..last].iter().position(|c| !is_vowel(*c))?;
    word.get(consonant + 1..)
}

/// What follows the vowel after a consonant in second place, the consonant after two vowels, or the third letter.
fn verb_region(word: &[char]) -> &[char] {
    let last = word.len() - 1;
    let vowels = |at: usize| is_vowel(word[at]);
    let after = |vowel: bool| (2..last).find(|at| vowels(*at) == vowel);
    let start = if vowels(1) { None } else { after(true) }
        .or_else(|| (vowels(0) && vowels(1)).then(|| after(false)).flatten())
        .map_or(3, |at| at + 1);
    word.get(start..).unwrap_or_default()
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u')
}

fn without_accent(c: char) -> char {
    match c {
        'á' | 'â' | 'ã' => 'a',
        'é' | 'ê' => 'e',
        'í' => 'i',
        'ó' | 'ô' | 'õ' => 'o',
        'ú' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        _ => c,
    }
}
