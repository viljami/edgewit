//! The languages Edgewit has an analyzer for, each built from the filters Lucene builds it from (ADRs 0113, 0118, 0119, 0121, 0122,
//! 0138 and 0177).

use waken_snowball::Algorithm;

use super::{
    char_filter::CharFilter,
    filter::{
        ENGLISH_STOP_WORDS, Filter, Lowercase, cjk::Bigrams, normalization::Normalization,
        words::Words,
    },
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
    Brazilian,
    Bulgarian,
    Catalan,
    Cjk,
    Czech,
    Danish,
    Dutch,
    English,
    Estonian,
    Finnish,
    French,
    Galician,
    German,
    Greek,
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
    Thai,
    Turkish,
}

impl Language {
    pub const ALL: [Self; 35] = [
        Self::Arabic,
        Self::Armenian,
        Self::Basque,
        Self::Bengali,
        Self::Brazilian,
        Self::Bulgarian,
        Self::Catalan,
        Self::Cjk,
        Self::Czech,
        Self::Danish,
        Self::Dutch,
        Self::English,
        Self::Estonian,
        Self::Finnish,
        Self::French,
        Self::Galician,
        Self::German,
        Self::Greek,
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
        Self::Thai,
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
            Self::Brazilian => "brazilian",
            Self::Bulgarian => "bulgarian",
            Self::Catalan => "catalan",
            Self::Cjk => "cjk",
            Self::Czech => "czech",
            Self::Danish => "danish",
            Self::Dutch => "dutch",
            Self::English => "english",
            Self::Estonian => "estonian",
            Self::Finnish => "finnish",
            Self::French => "french",
            Self::Galician => "galician",
            Self::German => "german",
            Self::Greek => "greek",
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
            Self::Thai => "thai",
            Self::Turkish => "turkish",
        }
    }

    #[must_use]
    pub fn tokenizer(self) -> Tokenizer {
        match self {
            Self::Persian => Tokenizer::Persian,
            Self::Thai => Tokenizer::Thai,
            _ => Tokenizer::Standard(MAX_TOKEN_LENGTH),
        }
    }

    /// What changes the text before the tokenizer.
    #[must_use]
    pub fn char_filters(self) -> Vec<CharFilter> {
        match self {
            Self::Thai => vec![CharFilter::Thai],
            _ => Vec::new(),
        }
    }

    /// The filters after the tokenizer, with `stop_words` in place of the language's own, and without stemming the words in
    /// `unstemmed`.
    #[must_use]
    pub fn filters(self, stop_words: Option<Words>, unstemmed: Words) -> Vec<Filter> {
        use Normalization::{
            Arabic, Bengali, Digits, German, Hindi, Indic, Persian, Romanian, Sorani, Thai,
        };
        let lowercase = || Filter::Lowercase(Lowercase::Any);
        let normalize = Filter::Normalize;
        let elision = |articles: &[&str]| Filter::Elision(Words::new(articles, true));
        let mut mark = Some(unstemmed)
            .filter(|words| !words.is_empty())
            .map(Filter::Mark);
        let mut filters = match self {
            Self::Arabic => vec![lowercase(), normalize(Digits)],
            Self::Bengali | Self::Hindi => {
                let own = if self == Self::Hindi { Hindi } else { Bengali };
                let mut filters = vec![lowercase(), normalize(Digits)];
                filters.extend(mark.take());
                filters.extend([normalize(Indic), normalize(own)]);
                filters
            }
            Self::Catalan => vec![elision(&["d", "l", "m", "n", "s", "t"]), lowercase()],
            Self::Cjk => vec![
                Filter::CjkWidth,
                lowercase(),
                Filter::CjkBigram(Bigrams::of_all()),
            ],
            Self::English => vec![Filter::EnglishPossessive, lowercase()],
            Self::French => vec![elision(&FRENCH_ARTICLES), lowercase()],
            Self::Greek => vec![Filter::Lowercase(Lowercase::Greek)],
            // `h`, `n` and `t` are what the tokenizer leaves of a prefix such as `t-` in `t-athair`.
            Self::Irish => vec![
                Filter::Stop(Words::new(["h", "n", "t"], true)),
                elision(&["b", "d", "m"]),
                Filter::Lowercase(Lowercase::Irish),
            ],
            Self::Italian => vec![elision(&ITALIAN_ARTICLES), lowercase()],
            Self::Persian => vec![
                lowercase(),
                normalize(Digits),
                normalize(Arabic),
                normalize(Persian),
            ],
            Self::Sorani => vec![normalize(Sorani), lowercase(), normalize(Digits)],
            Self::Thai => vec![
                lowercase(),
                normalize(Digits),
                normalize(Thai),
                Filter::RepeatThai,
            ],
            Self::Turkish => vec![Filter::Apostrophe, Filter::Lowercase(Lowercase::Turkish)],
            _ => vec![lowercase()],
        };
        filters.push(Filter::Stop(
            stop_words.unwrap_or_else(|| Words::new(self.stop_words(), false)),
        ));
        match self {
            Self::Arabic => filters.push(normalize(Arabic)),
            Self::German => filters.extend(mark.take().into_iter().chain([normalize(German)])),
            Self::Romanian => filters.push(normalize(Romanian)),
            _ => {}
        }
        filters.extend(mark);
        if self == Self::Dutch {
            filters.push(Filter::Overrides(
                DUTCH_STEMS
                    .iter()
                    .map(|&(word, stem)| (word.to_owned(), stem.to_owned()))
                    .collect(),
            ));
        }
        filters.extend(self.stemmer().map(Filter::Stem));
        filters
    }

    #[must_use]
    pub fn stop_words(self) -> &'static [&'static str] {
        match self {
            Self::Arabic => &stop_words::ARABIC,
            Self::Armenian => &stop_words::ARMENIAN,
            Self::Basque => &stop_words::BASQUE,
            Self::Bengali => &stop_words::BENGALI,
            Self::Brazilian => &stop_words::BRAZILIAN,
            Self::Bulgarian => &stop_words::BULGARIAN,
            Self::Catalan => &stop_words::CATALAN,
            Self::Cjk => &stop_words::CJK,
            Self::Czech => &stop_words::CZECH,
            Self::Danish => &stop_words::DANISH,
            Self::Dutch => &stop_words::DUTCH,
            Self::English => &ENGLISH_STOP_WORDS,
            Self::Estonian => &stop_words::ESTONIAN,
            Self::Finnish => &stop_words::FINNISH,
            Self::French => &stop_words::FRENCH,
            Self::Galician => &stop_words::GALICIAN,
            Self::German => &stop_words::GERMAN,
            Self::Greek => &stop_words::GREEK,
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
            Self::Thai => &stop_words::THAI,
            Self::Turkish => &stop_words::TURKISH,
        }
    }

    /// Chinese, Japanese, Korean and Thai have none.
    fn stemmer(self) -> Option<Stemmer> {
        Some(match self {
            Self::Cjk | Self::Thai => return None,
            Self::Arabic => Stemmer::Arabic,
            Self::Armenian => Stemmer::Snowball(Algorithm::Armenian),
            Self::Basque => Stemmer::Snowball(Algorithm::Basque),
            Self::Bengali => Stemmer::Bengali,
            Self::Brazilian => Stemmer::Brazilian,
            Self::Bulgarian => Stemmer::Bulgarian,
            Self::Catalan => Stemmer::Snowball(Algorithm::Catalan),
            Self::Czech => Stemmer::Czech,
            Self::Danish => Stemmer::Snowball(Algorithm::Danish),
            Self::Dutch => Stemmer::Snowball(Algorithm::DutchPorter),
            Self::English => Stemmer::Porter,
            Self::Estonian => Stemmer::Snowball(Algorithm::Estonian),
            Self::Finnish => Stemmer::Snowball(Algorithm::Finnish),
            Self::French => Stemmer::French,
            Self::Galician => Stemmer::Galician,
            Self::German => Stemmer::German,
            Self::Greek => Stemmer::Greek,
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
        })
    }
}

/// `FrenchAnalyzer`'s articles and conjunctions that lose their last vowel.
pub const FRENCH_ARTICLES: [&str; 13] = [
    "l", "m", "t", "qu", "n", "s", "j", "d", "c", "jusqu", "quoiqu", "lorsqu", "puisqu",
];

/// `ItalianAnalyzer`'s articles, alone and joined with a preposition.
const ITALIAN_ARTICLES: [&str; 21] = [
    "c", "l", "all", "dall", "dell", "nell", "sull", "coll", "pell", "gl", "agl", "dagl", "degl",
    "negl", "sugl", "un", "m", "t", "s", "v", "d",
];

/// `DutchAnalyzer`'s words with a given stem.
const DUTCH_STEMS: [(&str, &str); 4] = [
    ("bromfiets", "bromfiets"),
    ("ei", "eier"),
    ("fiets", "fiets"),
    ("kind", "kinder"),
];
