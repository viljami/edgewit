//! A token filter from its definition in the index settings or in an `_analyze` request.

use std::collections::BTreeMap;

use super::{
    ENGLISH_STOP_WORDS, Filter, Lowercase,
    normalization::Normalization,
    words::{self, Words},
};
use crate::{
    analysis::{
        language::FRENCH_ARTICLES,
        params::{Params, not_supported},
        refusal::Refusal,
        stemmer::{Stemmer, named},
    },
    error::IndexError,
    java_regex::JavaRegex,
};

/// OpenSearch's token filters that Edgewit does not have.
const OPENSEARCH_ONLY: [&str; 29] = [
    "common_grams",
    "concatenate_graph",
    "condition",
    "delimited_payload",
    "delimited_term_freq",
    "dictionary_decompounder",
    "dutch_stem",
    "edge_ngram",
    "flatten_graph",
    "french_stem",
    "german_stem",
    "hunspell",
    "hyphenation_decompounder",
    "keyword_repeat",
    "kstem",
    "min_hash",
    "multiplexer",
    "ngram",
    "nGram",
    "pattern_capture",
    "predicate_token_filter",
    "remove_duplicates",
    "russian_stem",
    "shingle",
    "synonym",
    "synonym_graph",
    "type_as_payload",
    "word_delimiter",
    "word_delimiter_graph",
];

/// The filters that OpenSearch has no version of without a definition.
const NEEDS_SETTINGS: [&str; 6] = [
    "keep",
    "keep_types",
    "keyword_marker",
    "pattern_replace",
    "stemmer_override",
    "condition",
];

impl Filter {
    /// The filter that OpenSearch has as `name` without a definition; `None` when it has none.
    ///
    /// # Errors
    ///
    /// Edgewit's `illegal_argument_exception` for one that only OpenSearch has.
    pub fn named(name: &str) -> Result<Option<Self>, Refusal> {
        match name {
            _ if NEEDS_SETTINGS.contains(&name) => Ok(None),
            "elision" => Ok(Some(Self::Elision(Words::new(FRENCH_ARTICLES, true)))),
            "truncate" => Ok(Some(Self::Truncate {
                length: 10,
                patterns: false,
            })),
            _ => Self::define(name, name, &Params::default()),
        }
    }

    /// Whether `name` is a filter that OpenSearch has only with settings of its own.
    #[must_use]
    pub fn needs_settings(name: &str) -> bool {
        NEEDS_SETTINGS.contains(&name)
    }

    /// The filter that `params` define as `name`, of the type `kind`; `None` for a type that does not exist.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for settings it refuses, and Edgewit's for a filter or a setting that only OpenSearch has.
    pub fn define(name: &str, kind: &str, params: &Params) -> Result<Option<Self>, Refusal> {
        if let Some(normalization) = Normalization::named(kind) {
            return Ok(Some(Self::Normalize(normalization)));
        }
        Ok(Some(match kind {
            "lowercase" => Self::Lowercase(lowercase(params)?),
            "uppercase" => Self::Uppercase,
            "stop" => Self::Stop(stop(params)?),
            "keep" => Self::Keep(keep(params)?),
            "keep_types" => keep_types(params)?,
            "length" => length(params)?,
            "limit" => Self::Limit {
                max: params
                    .int("max_token_count")?
                    .map_or(Ok(1), |max| positive(max, "maxTokenCount"))?,
                all: params.flag("consume_all_tokens", false)?,
            },
            "unique" => Self::Unique {
                same_position: params.flag("only_on_same_position", false)?,
            },
            "fingerprint" => fingerprint(params)?,
            "truncate" => Self::Truncate {
                length: params
                    .int("length")?
                    .and_then(|length| usize::try_from(length).ok())
                    .filter(|length| *length > 0)
                    .ok_or_else(|| {
                        IndexError::illegal_argument("length parameter must be provided")
                    })?,
                patterns: true,
            },
            "trim" => Self::Trim,
            "reverse" => Self::Reverse,
            "pattern_replace" => replace(name, params)?,
            "classic" => Self::Classic,
            "asciifolding" => {
                if params.flag("preserve_original", false)? {
                    return Err(
                        not_supported("[preserve_original]", "see the compatibility page").into(),
                    );
                }
                Self::AsciiFolding
            }
            "scandinavian_folding" => Self::ScandinavianFolding,
            "elision" => Self::Elision(articles(params)?),
            "apostrophe" => Self::Apostrophe,
            "cjk_width" => Self::CjkWidth,
            "cjk_bigram" => {
                params.refuse(&["ignored_scripts", "output_unigrams"])?;
                Self::CjkBigram
            }
            "keyword_marker" => marker(params)?,
            "stemmer_override" => Self::Overrides(overrides(params)?),
            "stemmer" => stemmer(params)?,
            "snowball" => {
                let language = params.string("language");
                Self::Stem(
                    named::of_snowball(language.as_deref().unwrap_or("English"))
                        .map_err(Refusal::Use)?,
                )
            }
            "porter_stem" => Self::Stem(Stemmer::Porter),
            "arabic_stem" => Self::Stem(Stemmer::Arabic),
            "brazilian_stem" => Self::Stem(Stemmer::Brazilian),
            "czech_stem" => Self::Stem(Stemmer::Czech),
            "persian_stem" => Self::Stem(Stemmer::Persian),
            _ if OPENSEARCH_ONLY.contains(&kind) => {
                return Err(not_supported(
                    &format!("filter [{kind}]"),
                    "see the compatibility page",
                )
                .into());
            }
            _ => return Ok(None),
        }))
    }
}

/// `value`, which must be 1 or more; `what` is Lucene's name for it.
fn positive(value: i32, what: &str) -> Result<usize, Refusal> {
    usize::try_from(value)
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| Refusal::on_use(format!("{what} must be greater than zero")))
}

fn lowercase(params: &Params) -> Result<Lowercase, Refusal> {
    match params.string("language").as_deref() {
        None => Ok(Lowercase::Any),
        Some(language) => match language.to_lowercase().as_str() {
            "greek" => Ok(Lowercase::Greek),
            "irish" => Ok(Lowercase::Irish),
            "turkish" => Ok(Lowercase::Turkish),
            _ => Err(Refusal::on_use(format!(
                "language [{language}] not support for lower case"
            ))),
        },
    }
}

fn stop(params: &Params) -> Result<Words, Refusal> {
    if !params.flag("remove_trailing", true)? {
        return Err(not_supported(
            "[remove_trailing] of [false]",
            "it is for suggesters, which Edgewit does not have",
        )
        .into());
    }
    let ignore_case = params.flag("ignore_case", false)?;
    Ok(words::stop_words(params, ignore_case)?
        .unwrap_or_else(|| Words::new(ENGLISH_STOP_WORDS, ignore_case)))
}

fn keep(params: &Params) -> Result<Words, Refusal> {
    params.refuse(&["keep_words_path"])?;
    let words = params.list("keep_words").ok_or_else(|| {
        IndexError::illegal_argument(
            "keep requires either `keep_words` or `keep_words_path` to be configured",
        )
    })?;
    Ok(Words::new(words, params.flag("keep_words_case", false)?))
}

fn keep_types(params: &Params) -> Result<Filter, Refusal> {
    let types = params.list("types").ok_or_else(|| {
        IndexError::illegal_argument("keep_types requires `types` to be configured")
    })?;
    let mode = params
        .string("mode")
        .unwrap_or_else(|| "include".to_owned());
    let exclude = match mode.to_lowercase().as_str() {
        "include" => false,
        "exclude" => true,
        _ => {
            return Err(IndexError::illegal_argument(format!(
                "`keep_types` tokenfilter mode can only be [include] or [exclude] but was [{mode}]."
            ))
            .into());
        }
    };
    Ok(Filter::KeepTypes { types, exclude })
}

fn length(params: &Params) -> Result<Filter, Refusal> {
    let min = params.int("min")?.unwrap_or(0);
    let max = params.int("max")?.unwrap_or(i32::MAX);
    let min = usize::try_from(min)
        .map_err(|_| Refusal::on_use("minimum length must be greater than or equal to zero"))?;
    match usize::try_from(max) {
        Ok(max) if max >= min => Ok(Filter::Length { min, max }),
        _ => Err(Refusal::on_use(
            "maximum length must not be greater than minimum length",
        )),
    }
}

pub(in crate::analysis) fn fingerprint(params: &Params) -> Result<Filter, Refusal> {
    let separator = params.string("separator").unwrap_or_else(|| " ".to_owned());
    let mut chars = separator.chars();
    let (Some(separator), None) = (chars.next(), chars.next()) else {
        return Err(IndexError::illegal_argument(format!(
            "Setting [separator] must be a single, non-null character. [{separator}] was provided."
        ))
        .into());
    };
    let max = params.int("max_output_size")?.unwrap_or(255);
    Ok(Filter::Fingerprint {
        separator,
        max: usize::try_from(max).unwrap_or(0),
    })
}

fn replace(name: &str, params: &Params) -> Result<Filter, Refusal> {
    let pattern = params.string("pattern").ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "pattern is missing for [{name}] token filter of type 'pattern_replace'"
        ))
    })?;
    let pattern = JavaRegex::new(&pattern, &params.string("flags").unwrap_or_default())?;
    Ok(Filter::Replace {
        with: pattern.replacement(&params.string("replacement").unwrap_or_default())?,
        pattern,
        all: params.flag("all", true)?,
    })
}

fn articles(params: &Params) -> Result<Words, Refusal> {
    params.refuse(&["articles_path"])?;
    let articles = params.list("articles").ok_or_else(|| {
        IndexError::illegal_argument(
            "elision filter requires [articles] or [articles_path] setting",
        )
    })?;
    Ok(Words::new(articles, params.flag("articles_case", false)?))
}

fn marker(params: &Params) -> Result<Filter, Refusal> {
    params.refuse(&["keywords_path"])?;
    let ignore_case = params.flag("ignore_case", false)?;
    let words = params.list("keywords");
    if let Some(pattern) = params.string("keywords_pattern") {
        if words.is_some() {
            return Err(IndexError::illegal_argument(
                "cannot specify both `keywords_pattern` and `keywords` or `keywords_path`",
            )
            .into());
        }
        return Ok(Filter::MarkPattern(JavaRegex::whole(&pattern)?));
    }
    let words = words.ok_or_else(|| {
        IndexError::illegal_argument(
            "keyword filter requires either `keywords`, `keywords_path`, or `keywords_pattern` to be configured",
        )
    })?;
    Ok(Filter::Mark(Words::new(words, ignore_case)))
}

/// `rules` such as `running, ran => run`. Of two for one word the first counts.
fn overrides(params: &Params) -> Result<BTreeMap<String, String>, Refusal> {
    params.refuse(&["rules_path"])?;
    let rules = params.list("rules").ok_or_else(|| {
        IndexError::illegal_argument(
            "stemmer override filter requires either `rules` or `rules_path` to be configured",
        )
    })?;
    let mut stems = BTreeMap::new();
    for (line, rule) in (1..).zip(&rules) {
        let invalid = || {
            IndexError::illegal_argument(format!(
                "Line [{line}]: Invalid keyword override rule: {rule}"
            ))
        };
        let (words, stem) = rule.split_once("=>").ok_or_else(invalid)?;
        let stem = stem.trim();
        let words: Vec<&str> = words.split(',').map(str::trim).collect();
        if stem.is_empty() || stem.contains(',') || stem.contains("=>") || words.contains(&"") {
            return Err(invalid().into());
        }
        for word in words {
            stems
                .entry(word.to_owned())
                .or_insert_with(|| stem.to_owned());
        }
    }
    Ok(stems)
}

fn stemmer(params: &Params) -> Result<Filter, Refusal> {
    let language = params
        .string("language")
        .or_else(|| params.string("name"))
        .unwrap_or_else(|| "porter".to_owned());
    if ["possessive_english", "possessiveenglish"].contains(&language.to_lowercase().as_str()) {
        return Ok(Filter::EnglishPossessive);
    }
    Ok(Filter::Stem(named::of_stemmer(&language)?))
}
