//! The languages Edgewit has an analyzer for, each built from the filters Lucene builds it from (ADRs 0113, 0118, 0119, 0121 and 0122).

use waken_snowball::Algorithm;

use super::{
    filter::{ENGLISH_STOP_WORDS, Filter, normalization::Normalization},
    stemmer::Stemmer,
    stop_words,
    tokenizer::{MAX_TOKEN_LENGTH, Tokenizer},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Arabic,
    Armenian,
    Basque,
    Bengali,
    Bulgarian,
    Catalan,
    Czech,
    Danish,
    Dutch,
    English,
    Estonian,
    Finnish,
    French,
    German,
    Hindi,
    Hungarian,
    Indonesian,
    Irish,
    Italian,
    Latvian,
    Lithuanian,
    Norwegian,
    Persian,
    Portuguese,
    Romanian,
    Russian,
    Sorani,
    Spanish,
    Swedish,
    Turkish,
}

impl Language {
    pub const ALL: [Self; 30] = [
        Self::Arabic,
        Self::Armenian,
        Self::Basque,
        Self::Bengali,
        Self::Bulgarian,
        Self::Catalan,
        Self::Czech,
        Self::Danish,
        Self::Dutch,
        Self::English,
        Self::Estonian,
        Self::Finnish,
        Self::French,
        Self::German,
        Self::Hindi,
        Self::Hungarian,
        Self::Indonesian,
        Self::Irish,
        Self::Italian,
        Self::Latvian,
        Self::Lithuanian,
        Self::Norwegian,
        Self::Persian,
        Self::Portuguese,
        Self::Romanian,
        Self::Russian,
        Self::Sorani,
        Self::Spanish,
        Self::Swedish,
        Self::Turkish,
    ];

    /// The analyzer's name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Arabic => "arabic",
            Self::Armenian => "armenian",
            Self::Basque => "basque",
            Self::Bengali => "bengali",
            Self::Bulgarian => "bulgarian",
            Self::Catalan => "catalan",
            Self::Czech => "czech",
            Self::Danish => "danish",
            Self::Dutch => "dutch",
            Self::English => "english",
            Self::Estonian => "estonian",
            Self::Finnish => "finnish",
            Self::French => "french",
            Self::German => "german",
            Self::Hindi => "hindi",
            Self::Hungarian => "hungarian",
            Self::Indonesian => "indonesian",
            Self::Irish => "irish",
            Self::Italian => "italian",
            Self::Latvian => "latvian",
            Self::Lithuanian => "lithuanian",
            Self::Norwegian => "norwegian",
            Self::Persian => "persian",
            Self::Portuguese => "portuguese",
            Self::Romanian => "romanian",
            Self::Russian => "russian",
            Self::Sorani => "sorani",
            Self::Spanish => "spanish",
            Self::Swedish => "swedish",
            Self::Turkish => "turkish",
        }
    }

    #[must_use]
    pub fn tokenizer(self) -> Tokenizer {
        match self {
            Self::Persian => Tokenizer::Persian,
            _ => Tokenizer::Standard(MAX_TOKEN_LENGTH),
        }
    }

    /// The filters after the tokenizer.
    #[must_use]
    pub fn filters(self) -> Vec<Filter> {
        use Normalization::{
            Arabic, Bengali, Digits, German, Hindi, Indic, Persian, Romanian, Sorani,
        };
        let mut filters = match self {
            Self::Arabic => vec![Filter::Lowercase, Filter::Normalize(Digits)],
            Self::Bengali => vec![
                Filter::Lowercase,
                Filter::Normalize(Digits),
                Filter::Normalize(Indic),
                Filter::Normalize(Bengali),
            ],
            Self::Catalan => vec![
                Filter::Elision(&["d", "l", "m", "n", "s", "t"]),
                Filter::Lowercase,
            ],
            Self::English => vec![Filter::EnglishPossessive, Filter::Lowercase],
            Self::French => vec![Filter::Elision(&FRENCH_ARTICLES), Filter::Lowercase],
            Self::Hindi => vec![
                Filter::Lowercase,
                Filter::Normalize(Digits),
                Filter::Normalize(Indic),
                Filter::Normalize(Hindi),
            ],
            // `h`, `n` and `t` are what the tokenizer leaves of a prefix such as `t-` in `t-athair`.
            Self::Irish => vec![
                Filter::StopWords(&["H", "N", "T", "h", "n", "t"]),
                Filter::Elision(&["b", "d", "m"]),
                Filter::IrishLowercase,
            ],
            Self::Italian => vec![Filter::Elision(&ITALIAN_ARTICLES), Filter::Lowercase],
            Self::Persian => vec![
                Filter::Lowercase,
                Filter::Normalize(Digits),
                Filter::Normalize(Arabic),
                Filter::Normalize(Persian),
            ],
            Self::Sorani => vec![
                Filter::Normalize(Sorani),
                Filter::Lowercase,
                Filter::Normalize(Digits),
            ],
            Self::Turkish => vec![Filter::Apostrophe, Filter::TurkishLowercase],
            _ => vec![Filter::Lowercase],
        };
        filters.push(Filter::StopWords(self.stop_words()));
        match self {
            Self::Arabic => filters.push(Filter::Normalize(Arabic)),
            Self::German => filters.push(Filter::Normalize(German)),
            Self::Romanian => filters.push(Filter::Normalize(Romanian)),
            _ => {}
        }
        filters.push(Filter::Stem(self.stemmer()));
        filters
    }

    fn stop_words(self) -> &'static [&'static str] {
        match self {
            Self::Arabic => &stop_words::ARABIC,
            Self::Armenian => &stop_words::ARMENIAN,
            Self::Basque => &stop_words::BASQUE,
            Self::Bengali => &stop_words::BENGALI,
            Self::Bulgarian => &stop_words::BULGARIAN,
            Self::Catalan => &stop_words::CATALAN,
            Self::Czech => &stop_words::CZECH,
            Self::Danish => &stop_words::DANISH,
            Self::Dutch => &stop_words::DUTCH,
            Self::English => &ENGLISH_STOP_WORDS,
            Self::Estonian => &stop_words::ESTONIAN,
            Self::Finnish => &stop_words::FINNISH,
            Self::French => &stop_words::FRENCH,
            Self::German => &stop_words::GERMAN,
            Self::Hindi => &stop_words::HINDI,
            Self::Hungarian => &stop_words::HUNGARIAN,
            Self::Indonesian => &stop_words::INDONESIAN,
            Self::Irish => &stop_words::IRISH,
            Self::Italian => &stop_words::ITALIAN,
            Self::Latvian => &stop_words::LATVIAN,
            Self::Lithuanian => &stop_words::LITHUANIAN,
            Self::Norwegian => &stop_words::NORWEGIAN,
            Self::Persian => &stop_words::PERSIAN,
            Self::Portuguese => &stop_words::PORTUGUESE,
            Self::Romanian => &stop_words::ROMANIAN,
            Self::Russian => &stop_words::RUSSIAN,
            Self::Sorani => &stop_words::SORANI,
            Self::Spanish => &stop_words::SPANISH,
            Self::Swedish => &stop_words::SWEDISH,
            Self::Turkish => &stop_words::TURKISH,
        }
    }

    fn stemmer(self) -> Stemmer {
        match self {
            Self::Arabic => Stemmer::Arabic,
            Self::Armenian => Stemmer::Snowball(Algorithm::Armenian),
            Self::Basque => Stemmer::Snowball(Algorithm::Basque),
            Self::Bengali => Stemmer::Bengali,
            Self::Bulgarian => Stemmer::Bulgarian,
            Self::Catalan => Stemmer::Snowball(Algorithm::Catalan),
            Self::Czech => Stemmer::Czech,
            Self::Danish => Stemmer::Snowball(Algorithm::Danish),
            Self::Dutch => Stemmer::Dutch,
            Self::English => Stemmer::Porter,
            Self::Estonian => Stemmer::Snowball(Algorithm::Estonian),
            Self::Finnish => Stemmer::Snowball(Algorithm::Finnish),
            Self::French => Stemmer::French,
            Self::German => Stemmer::German,
            Self::Hindi => Stemmer::Hindi,
            Self::Hungarian => Stemmer::Snowball(Algorithm::Hungarian),
            Self::Indonesian => Stemmer::Indonesian,
            Self::Irish => Stemmer::Snowball(Algorithm::Irish),
            Self::Italian => Stemmer::Italian,
            Self::Latvian => Stemmer::Latvian,
            Self::Lithuanian => Stemmer::Snowball(Algorithm::Lithuanian),
            Self::Norwegian => Stemmer::Norwegian,
            Self::Persian => Stemmer::Persian,
            Self::Portuguese => Stemmer::Portuguese,
            Self::Romanian => Stemmer::Snowball(Algorithm::Romanian),
            Self::Russian => Stemmer::Snowball(Algorithm::Russian),
            Self::Sorani => Stemmer::Sorani,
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
