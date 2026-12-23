//! The algorithms that cut a word to its stem, as Lucene 10.6 has them. Most are Snowball's generated code; where that
//! is newer than Lucene's, the difference is undone here.

mod arabic_script;
mod brazilian;
mod caumanns;
mod galician;
mod german;
mod greek;
mod indic;
mod indonesian;
mod kstem;
mod latvian;
mod light;
mod minimal;
pub mod named;
mod northern;
mod older;
mod portuguese;
mod rslp;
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
    /// Snowball's Norwegian stemmer as it was before it spared some words in `-ers` and took `ê`, `ò`, `ó` and `ô` for
    /// vowels.
    Norwegian,
    /// Snowball's older Swedish stemmer.
    Swedish,
    /// Snowball's older German stemmer.
    OlderGerman,
    /// Snowball's stemmers for these languages without what is newer than Lucene's.
    OlderEnglish,
    OlderFrench,
    OlderSpanish,
    OlderTurkish,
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
    /// Light stemmers.
    LightFinnish,
    LightHungarian,
    LightNorwegian,
    LightNynorsk,
    LightRussian,
    LightSwedish,
    /// Those that undo plurals and little more.
    MinimalEnglish,
    MinimalFrench,
    MinimalGalician,
    MinimalGerman,
    MinimalNorwegian,
    MinimalNynorsk,
    MinimalPortuguese,
    PluralEnglish,
    /// Krovetz's stemmer for English.
    Krovetz,
    /// The RSLP stemmer for Portuguese.
    PortugueseRslp,
    /// What `german_stem` has.
    Caumanns,
}

impl Stemmer {
    /// The stem of `word`, which is in lower case.
    #[must_use]
    pub fn stem(self, word: &str) -> String {
        match self {
            Self::Porter => porter::stem(word),
            Self::Snowball(algorithm) => snowball(algorithm, word),
            Self::Norwegian => norwegian(word),
            Self::Swedish => swedish::stem(word),
            Self::OlderGerman => german::stem(word),
            Self::OlderEnglish => older::english(word),
            Self::OlderFrench => older::french(word),
            Self::OlderSpanish => older::spanish(word),
            Self::OlderTurkish => older::turkish(word),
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
            Self::LightFinnish => northern::finnish(word),
            Self::LightHungarian => northern::hungarian(word),
            Self::LightNorwegian => northern::bokmaal(word),
            Self::LightNynorsk => northern::nynorsk(word),
            Self::LightRussian => northern::russian(word),
            Self::LightSwedish => northern::swedish(word),
            Self::MinimalEnglish => minimal::english(word),
            Self::MinimalFrench => minimal::french(word),
            Self::MinimalGalician => galician::minimal(word),
            Self::MinimalGerman => minimal::german(word),
            Self::MinimalNorwegian => minimal::bokmaal(word),
            Self::MinimalNynorsk => minimal::nynorsk(word),
            Self::MinimalPortuguese => portuguese::minimal(word),
            Self::PluralEnglish => minimal::english_plural(word),
            Self::Krovetz => kstem::stem(word),
            Self::PortugueseRslp => portuguese::stem(word),
            Self::Caumanns => caumanns::stem(word),
        }
    }
}

fn snowball(algorithm: Algorithm, word: &str) -> String {
    waken_snowball::stem(algorithm, word).into_owned()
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
