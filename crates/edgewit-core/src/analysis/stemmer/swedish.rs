//! Snowball's Swedish stemmer as Lucene has it: Snowball 3.0, which `waken_snowball` follows, takes more endings off.
//! Under the BSD licence, copyright (c) 2001 Dr Martin Porter and (c) 2002 Richard Boulton.
//! <https://snowballstem.org/algorithms/swedish/stemmer.html>

const MAIN_ENDINGS: [&str; 36] = [
    "a", "arna", "erna", "heterna", "orna", "ad", "e", "ade", "ande", "arne", "are", "aste", "en",
    "anden", "aren", "heten", "ern", "ar", "er", "heter", "or", "as", "arnas", "ernas", "ornas",
    "es", "ades", "andes", "ens", "arens", "hetens", "erns", "at", "andet", "het", "ast",
];

pub fn stem(word: &str) -> String {
    let mut word = word.to_owned();
    let Some(from) = endings_start(&word) else {
        return word;
    };
    let longest = MAIN_ENDINGS
        .iter()
        .filter(|ending| word[from..].ends_with(**ending))
        .map(|ending| ending.len())
        .max();
    if let Some(length) = longest {
        word.truncate(word.len() - length);
    } else if word[from..].ends_with('s')
        && word[..word.len() - 1].ends_with(|c| "bcdfghjklmnoprtvy".contains(c))
    {
        word.pop();
    }
    // The first rule can cut no further than `from`.
    if ["dd", "gd", "nn", "dt", "gt", "kt", "tt"]
        .iter()
        .any(|pair| word[from..].ends_with(pair))
    {
        word.pop();
    }
    let region = &word[from..];
    if let Some(ending) = ["lig", "els", "ig"].iter().find(|e| region.ends_with(**e)) {
        word.truncate(word.len() - ending.len());
    } else if region.ends_with("fullt")
        || region.ends_with("öst")
            && word[..word.len() - "öst".len()].ends_with(|c| "iklnprtuv".contains(c))
    {
        word.pop();
    }
    word
}

/// Where endings count from: after the first vowel and the consonant that follows it, and after the third letter.
fn endings_start(word: &str) -> Option<usize> {
    let third = word
        .char_indices()
        .nth(2)
        .map(|(at, c)| at + c.len_utf8())?;
    let is_vowel = |c: char| "aeiouyäåö".contains(c);
    let vowel = word.find(is_vowel)?;
    let consonant = word[vowel..].find(|c| !is_vowel(c))? + vowel;
    let after = consonant + word[consonant..].chars().next()?.len_utf8();
    Some(after.max(third))
}
