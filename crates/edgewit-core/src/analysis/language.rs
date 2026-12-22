//! The languages Edgewit has an analyzer for, each built from the filters Lucene builds it from (ADRs 0113, 0118, 0119 and 0121).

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
    French,
    German,
    Hungarian,
    Irish,
    Italian,
    Lithuanian,
    Norwegian,
    Portuguese,
    Romanian,
    Russian,
    Spanish,
    Swedish,
    Turkish,
}

impl Language {
    pub const ALL: [Self; 21] = [
        Self::Armenian,
        Self::Basque,
        Self::Catalan,
        Self::Danish,
        Self::Dutch,
        Self::English,
        Self::Estonian,
        Self::Finnish,
        Self::French,
        Self::German,
        Self::Hungarian,
        Self::Irish,
        Self::Italian,
        Self::Lithuanian,
        Self::Norwegian,
        Self::Portuguese,
        Self::Romanian,
        Self::Russian,
        Self::Spanish,
        Self::Swedish,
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
            Self::French => "french",
            Self::German => "german",
            Self::Hungarian => "hungarian",
            Self::Irish => "irish",
            Self::Italian => "italian",
            Self::Lithuanian => "lithuanian",
            Self::Norwegian => "norwegian",
            Self::Portuguese => "portuguese",
            Self::Romanian => "romanian",
            Self::Russian => "russian",
            Self::Spanish => "spanish",
            Self::Swedish => "swedish",
            Self::Turkish => "turkish",
        }
    }

    /// The filters after the `standard` tokenizer.
    #[must_use]
    pub fn filters(self) -> Vec<Filter> {
        let mut filters = match self {
            Self::Catalan => vec![
                Filter::Elision(&["d", "l", "m", "n", "s", "t"]),
                Filter::Lowercase,
            ],
            Self::English => vec![Filter::EnglishPossessive, Filter::Lowercase],
            Self::French => vec![Filter::Elision(&FRENCH_ARTICLES), Filter::Lowercase],
            // `h`, `n` and `t` are what the tokenizer leaves of a prefix such as `t-` in `t-athair`.
            Self::Irish => vec![
                Filter::StopWords(&["H", "N", "T", "h", "n", "t"]),
                Filter::Elision(&["b", "d", "m"]),
                Filter::IrishLowercase,
            ],
            Self::Italian => vec![Filter::Elision(&ITALIAN_ARTICLES), Filter::Lowercase],
            Self::Turkish => vec![Filter::Apostrophe, Filter::TurkishLowercase],
            _ => vec![Filter::Lowercase],
        };
        filters.push(Filter::StopWords(self.stop_words()));
        match self {
            Self::German => filters.push(Filter::GermanNormalization),
            Self::Romanian => filters.push(Filter::RomanianNormalization),
            _ => {}
        }
        filters.push(Filter::Stem(self.stemmer()));
        filters
    }

    fn stop_words(self) -> &'static [&'static str] {
        match self {
            Self::Armenian => &stop_words::ARMENIAN,
            Self::Basque => &stop_words::BASQUE,
            Self::Catalan => &stop_words::CATALAN,
            Self::Danish => &stop_words::DANISH,
            Self::Dutch => &stop_words::DUTCH,
            Self::English => &ENGLISH_STOP_WORDS,
            Self::Estonian => &stop_words::ESTONIAN,
            Self::Finnish => &stop_words::FINNISH,
            Self::French => &stop_words::FRENCH,
            Self::German => &stop_words::GERMAN,
            Self::Hungarian => &stop_words::HUNGARIAN,
            Self::Irish => &stop_words::IRISH,
            Self::Italian => &stop_words::ITALIAN,
            Self::Lithuanian => &stop_words::LITHUANIAN,
            Self::Norwegian => &stop_words::NORWEGIAN,
            Self::Portuguese => &stop_words::PORTUGUESE,
            Self::Romanian => &stop_words::ROMANIAN,
            Self::Russian => &stop_words::RUSSIAN,
            Self::Spanish => &stop_words::SPANISH,
            Self::Swedish => &stop_words::SWEDISH,
            Self::Turkish => &stop_words::TURKISH,
        }
    }

    fn stemmer(self) -> Stemmer {
        match self {
            Self::Armenian => Stemmer::Snowball(Algorithm::Armenian),
            Self::Basque => Stemmer::Snowball(Algorithm::Basque),
            Self::Catalan => Stemmer::Snowball(Algorithm::Catalan),
            Self::Danish => Stemmer::Snowball(Algorithm::Danish),
            Self::Dutch => Stemmer::Dutch,
            Self::English => Stemmer::Porter,
            Self::Estonian => Stemmer::Snowball(Algorithm::Estonian),
            Self::Finnish => Stemmer::Snowball(Algorithm::Finnish),
            Self::French => Stemmer::French,
            Self::German => Stemmer::German,
            Self::Hungarian => Stemmer::Snowball(Algorithm::Hungarian),
            Self::Irish => Stemmer::Snowball(Algorithm::Irish),
            Self::Italian => Stemmer::Italian,
            Self::Lithuanian => Stemmer::Snowball(Algorithm::Lithuanian),
            Self::Norwegian => Stemmer::Norwegian,
            Self::Portuguese => Stemmer::Portuguese,
            Self::Romanian => Stemmer::Snowball(Algorithm::Romanian),
            Self::Russian => Stemmer::Snowball(Algorithm::Russian),
            Self::Spanish => Stemmer::Spanish,
            Self::Swedish => Stemmer::Swedish,
            Self::Turkish => Stemmer::Snowball(Algorithm::Turkish),
        }
    }
}

/// `FrenchAnalyzer`'s articles and conjunctions that lose their last vowel.
const FRENCH_ARTICLES: [&str; 13] = [
    "l", "m", "t", "qu", "n", "s", "j", "d", "c", "jusqu", "quoiqu", "lorsqu", "puisqu",
];

/// `ItalianAnalyzer`'s articles, alone and joined with a preposition.
const ITALIAN_ARTICLES: [&str; 21] = [
    "c", "l", "all", "dall", "dell", "nell", "sull", "coll", "pell", "gl", "agl", "dagl", "degl",
    "negl", "sugl", "un", "m", "t", "s", "v", "d",
];
