//! The languages Edgewit has an analyzer for, each built from the filters Lucene builds it from (ADRs 0113, 0118 and 0119).

use waken_snowball::Algorithm;

use super::{
    filter::{ENGLISH_STOP_WORDS, Filter},
    stemmer::Stemmer,
    stop_words,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Armenian,
    Basque,
    Catalan,
    Danish,
    Dutch,
    English,
    Estonian,
    Finnish,
    Hungarian,
    Irish,
    Lithuanian,
    Norwegian,
    Romanian,
    Russian,
    Turkish,
}

impl Language {
    pub const ALL: [Self; 15] = [
        Self::Armenian,
        Self::Basque,
        Self::Catalan,
        Self::Danish,
        Self::Dutch,
        Self::English,
        Self::Estonian,
        Self::Finnish,
        Self::Hungarian,
        Self::Irish,
        Self::Lithuanian,
        Self::Norwegian,
        Self::Romanian,
        Self::Russian,
        Self::Turkish,
    ];

    /// The analyzer's name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Armenian => "armenian",
            Self::Basque => "basque",
            Self::Catalan => "catalan",
            Self::Danish => "danish",
            Self::Dutch => "dutch",
            Self::English => "english",
            Self::Estonian => "estonian",
            Self::Finnish => "finnish",
            Self::Hungarian => "hungarian",
            Self::Irish => "irish",
            Self::Lithuanian => "lithuanian",
            Self::Norwegian => "norwegian",
            Self::Romanian => "romanian",
            Self::Russian => "russian",
            Self::Turkish => "turkish",
        }
    }

    /// The filters after the `standard` tokenizer.
    #[must_use]
    pub fn filters(self) -> Vec<Filter> {
        let snowball = |algorithm| Filter::Stem(Stemmer::Snowball(algorithm));
        match self {
            Self::Armenian => vec![
                Filter::Lowercase,
                Filter::StopWords(&stop_words::ARMENIAN),
                snowball(Algorithm::Armenian),
            ],
            Self::Basque => vec![
                Filter::Lowercase,
                Filter::StopWords(&stop_words::BASQUE),
                snowball(Algorithm::Basque),
            ],
            Self::Catalan => vec![
                Filter::Elision(&["d", "l", "m", "n", "s", "t"]),
                Filter::Lowercase,
                Filter::StopWords(&stop_words::CATALAN),
                snowball(Algorithm::Catalan),
            ],
            Self::Danish => vec![
                Filter::Lowercase,
                Filter::StopWords(&stop_words::DANISH),
                snowball(Algorithm::Danish),
            ],
            Self::Dutch => vec![
                Filter::Lowercase,
                Filter::StopWords(&stop_words::DUTCH),
                Filter::Stem(Stemmer::Dutch),
            ],
            Self::English => vec![
                Filter::EnglishPossessive,
                Filter::Lowercase,
                Filter::StopWords(&ENGLISH_STOP_WORDS),
                Filter::Stem(Stemmer::Porter),
            ],
            Self::Estonian => vec![
                Filter::Lowercase,
                Filter::StopWords(&stop_words::ESTONIAN),
                snowball(Algorithm::Estonian),
            ],
            Self::Finnish => vec![
                Filter::Lowercase,
                Filter::StopWords(&stop_words::FINNISH),
                snowball(Algorithm::Finnish),
            ],
            Self::Hungarian => vec![
                Filter::Lowercase,
                Filter::StopWords(&stop_words::HUNGARIAN),
                snowball(Algorithm::Hungarian),
            ],
            // `h`, `n` and `t` are what the tokenizer leaves of a prefix such as `t-` in `t-athair`.
            Self::Irish => vec![
                Filter::StopWords(&["H", "N", "T", "h", "n", "t"]),
                Filter::Elision(&["b", "d", "m"]),
                Filter::IrishLowercase,
                Filter::StopWords(&stop_words::IRISH),
                snowball(Algorithm::Irish),
            ],
            Self::Lithuanian => vec![
                Filter::Lowercase,
                Filter::StopWords(&stop_words::LITHUANIAN),
                snowball(Algorithm::Lithuanian),
            ],
            Self::Norwegian => vec![
                Filter::Lowercase,
                Filter::StopWords(&stop_words::NORWEGIAN),
                Filter::Stem(Stemmer::Norwegian),
            ],
            Self::Romanian => vec![
                Filter::Lowercase,
                Filter::StopWords(&stop_words::ROMANIAN),
                Filter::RomanianNormalization,
                snowball(Algorithm::Romanian),
            ],
            Self::Russian => vec![
                Filter::Lowercase,
                Filter::StopWords(&stop_words::RUSSIAN),
                snowball(Algorithm::Russian),
            ],
            Self::Turkish => vec![
                Filter::Apostrophe,
                Filter::TurkishLowercase,
                Filter::StopWords(&stop_words::TURKISH),
                snowball(Algorithm::Turkish),
            ],
        }
    }
}
