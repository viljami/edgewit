//! The algorithms that cut a word to its stem, as Lucene 10.6 has them. Most are Snowball's generated code; where that
//! is newer than Lucene's, the difference is undone here.

mod arabic_script;
mod brazilian;
mod galician;
mod greek;
mod indic;
mod indonesian;
mod latvian;
mod light;
mod rules;
mod slavic;
mod swedish;

use waken_snowball::Algorithm;

use super::porter;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stemmer {
    /// Lucene's `PorterStemFilter`.
    Porter,
    /// A Snowball stemmer that agrees with Lucene's.
    Snowball(Algorithm),
    /// Snowball's older Dutch stemmer, by Martin Porter, after Lucene's list of words with a given stem.
    Dutch,
    /// Snowball's Norwegian stemmer as it was before it spared some words in `-ers` and took `ê`, `ò`, `ó` and `ô` for
    /// vowels.
    Norwegian,
    /// Snowball's older Swedish stemmer.
    Swedish,
    French,
    German,
    Italian,
    Portuguese,
    Spanish,
    Arabic,
    Bengali,
    Bulgarian,
    Czech,
    Hindi,
    Indonesian,
    Latvian,
    Persian,
    Sorani,
    Brazilian,
    Galician,
    Greek,
}

/// `DutchAnalyzer`'s words with a given stem.
const DUTCH_STEMS: [(&str, &str); 4] = [
    ("bromfiets", "bromfiets"),
    ("ei", "eier"),
    ("fiets", "fiets"),
    ("kind", "kinder"),
];

impl Stemmer {
    /// The stem of `word`, which is in lower case.
    #[must_use]
    pub fn stem(self, word: &str) -> String {
        match self {
            Self::Porter => porter::stem(word),
            Self::Snowball(algorithm) => snowball(algorithm, word),
            Self::Dutch => given_stem(word)
                .map_or_else(|| snowball(Algorithm::DutchPorter, word), ToOwned::to_owned),
            Self::Norwegian => norwegian(word),
            Self::Swedish => swedish::stem(word),
            Self::French => light::french(word),
            Self::German => light::german(word),
            Self::Italian => light::italian(word),
            Self::Portuguese => light::portuguese(word),
            Self::Spanish => light::spanish(word),
            Self::Arabic => arabic_script::arabic(word),
            Self::Bengali => indic::bengali(word),
            Self::Bulgarian => slavic::bulgarian(word),
            Self::Czech => slavic::czech(word),
            Self::Hindi => indic::hindi(word),
            Self::Indonesian => indonesian::stem(word),
            Self::Latvian => latvian::stem(word),
            Self::Persian => arabic_script::persian(word),
            Self::Sorani => arabic_script::sorani(word),
            Self::Brazilian => brazilian::stem(word),
            Self::Galician => galician::stem(word),
            Self::Greek => greek::stem(word),
        }
    }

    /// Whether `word` has a given stem, which Lucene marks with the `keyword` attribute.
    #[must_use]
    pub fn is_given(self, word: &str) -> bool {
        self == Self::Dutch && given_stem(word).is_some()
    }
}

fn snowball(algorithm: Algorithm, word: &str) -> String {
    waken_snowball::stem(algorithm, word).into_owned()
}

fn given_stem(word: &str) -> Option<&'static str> {
    DUTCH_STEMS
        .iter()
        .find(|(given, _)| *given == word)
        .map(|(_, stem)| *stem)
}

/// Lucene takes the ending `-ers` off every word where endings count, and the `-s` alone off one where only that does.
/// Endings count from the third letter on, after the first vowel and the consonant that follows it.
fn norwegian(word: &str) -> String {
    let Some(start) = word.strip_suffix("ers") else {
        return newer_norwegian(word);
    };
    let consonant_after_vowel = start
        .chars()
        .skip_while(|c| !is_norwegian_vowel(*c))
        .any(|c| !is_norwegian_vowel(c));
    if consonant_after_vowel && start.chars().count() >= 3 {
        // `-ane` is an ending both versions take off in the same place, before they look for the next one.
        newer_norwegian(&format!("{start}ane"))
    } else if start.is_empty() {
        word.to_owned()
    } else {
        format!("{start}er")
    }
}

/// Snowball's present stemmer, with a letter no word has in place of each vowel that Lucene's takes for a consonant.
fn newer_norwegian(word: &str) -> String {
    const VOWELS: [(char, char); 4] = [
        ('ê', '\u{E000}'),
        ('ò', '\u{E001}'),
        ('ó', '\u{E002}'),
        ('ô', '\u{E003}'),
    ];
    let hidden = VOWELS
        .iter()
        .fold(word.to_owned(), |word, (vowel, letter)| {
            word.replace(*vowel, &letter.to_string())
        });
    let stem = snowball(Algorithm::Norwegian, &hidden);
    VOWELS.iter().fold(stem, |stem, (vowel, letter)| {
        stem.replace(*letter, &vowel.to_string())
    })
}

fn is_norwegian_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'æ' | 'å' | 'ø')
}

#[cfg(test)]
mod tests;
