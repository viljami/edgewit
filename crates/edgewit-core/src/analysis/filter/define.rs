//! A token filter from its definition in the index settings or in an `_analyze` request.

use std::collections::BTreeMap;

use super::{
    ENGLISH_STOP_WORDS, Filter, Lowercase,
    cjk::Bigrams,
    compound::Compound,
    concatenate::Concatenate,
    delimited::Delimited,
    grams::Grams,
    hunspell::Hunspell,
    min_hash::MinHash,
    normalization::Normalization,
    parts::Parts,
    shingle::Shingles,
    words::{self, Words},
};
use crate::{
    analysis::{
        differences::Differences,
        language::FRENCH_ARTICLES,
        params::{Params, not_supported},
        refusal::Refusal,
        stemmer::{Stemmer, named},
    },
    error::IndexError,
    java_regex::JavaRegex,
};

/// OpenSearch's token filters that Edgewit does not have.
const OPENSEARCH_ONLY: [&str; 2] = ["condition", "predicate_token_filter"];

/// The filters that OpenSearch has no version of without a definition.
const NEEDS_SETTINGS: [&str; 13] = [
    "dictionary_decompounder",
    "hunspell",
    "hyphenation_decompounder",
    "keep",
    "keep_types",
    "keyword_marker",
    "pattern_capture",
    "pattern_replace",
    "predicate_token_filter",
    "stemmer_override",
    "synonym",
    "synonym_graph",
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
            "common_grams" => Ok(Some(Self::Common {
                words: Words::default(),
                query: false,
            })),
            "edge_ngram" => Ok(Some(Self::Grams(Grams::first_letter()))),
            "nGram" | "edgeNGram" => Err(renamed(name)),
            // The two types that no index can define.
            "keyword_repeat" => Ok(Some(Self::Repeat)),
            "type_as_payload" => Ok(Some(Self::TypeAsPayload)),
            _ => Self::define(name, name, &Params::default(), &Differences::default()),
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
    pub fn define(
        name: &str,
        kind: &str,
        params: &Params,
        differences: &Differences,
    ) -> Result<Option<Self>, Refusal> {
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
                    Self::Folded
                } else {
                    Self::AsciiFolding
                }
            }
            "scandinavian_folding" => Self::ScandinavianFolding,
            "elision" => Self::Elision(articles(params)?),
            "apostrophe" => Self::Apostrophe,
            "cjk_width" => Self::CjkWidth,
            "cjk_bigram" => Self::CjkBigram(Bigrams::define(params)?),
            "dictionary_decompounder" => Self::Compound(Compound::define(name, params, false)?),
            "hyphenation_decompounder" => Self::Compound(Compound::define(name, params, true)?),
            "concatenate_graph" => Self::Concatenate(Concatenate::define(params)?),
            "ngram" | "nGram" => Self::Grams(Grams::define(params, Some(differences.ngrams()))?),
            "edge_ngram" => Self::Grams(Grams::define(params, None)?),
            // OpenSearch's words, though it is a filter.
            "edgeNGram" => {
                return Err(IndexError::illegal_argument(
                    "The [edgeNGram] tokenizer name was deprecated pre 1.0. Please change the tokenizer name to \
                     [edge_ngram] for indices created in versions 3.0 or higher instead.",
                )
                .into());
            }
            "shingle" => Self::Shingles(Shingles::define(params, differences.shingles())?),
            "remove_duplicates" => Self::Once,
            "pattern_capture" => captures(name, params)?,
            "common_grams" => common(params)?,
            "word_delimiter" => Self::Parts(Box::new(Parts::define(params, false)?)),
            "word_delimiter_graph" => Self::PartsGraph(Box::new(Parts::define(params, true)?)),
            "min_hash" => Self::MinHash(MinHash::define(params)?),
            "hunspell" => Self::Hunspell(Hunspell::define(params)?),
            "flatten_graph" => Self::Flatten,
            "delimited_payload" => Self::Delimited(Delimited::payload(params)?),
            "delimited_term_freq" => Self::Delimited(Delimited::frequency(params)?),
            "standard" => {
                return Err(Refusal::on_use(
                    "The [standard] token filter has been removed.",
                ));
            }
            "keyword_marker" => marker(params)?,
            "stemmer_override" => Self::Overrides(overrides(params)?),
            "stemmer" => stemmer(params)?,
            "snowball" => {
                Self::Stem(named::of_snowball(&named::language(params)).map_err(Refusal::Use)?)
            }
            "porter_stem" => Self::Stem(Stemmer::Porter),
            "arabic_stem" => Self::Stem(Stemmer::Arabic),
            "brazilian_stem" => Self::Stem(Stemmer::Brazilian),
            "czech_stem" => Self::Stem(Stemmer::Czech),
            "persian_stem" => Self::Stem(Stemmer::Persian),
            "kstem" => Self::Stem(Stemmer::Krovetz),
            "russian_stem" => Self::Stem(named::of_snowball("russian")?),
            "dutch_stem" => with_exclusion(named::of_snowball("dutch")?, params)?,
            "french_stem" => with_exclusion(named::of_snowball("french")?, params)?,
            "german_stem" => with_exclusion(Stemmer::Caumanns, params)?,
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
pub(super) fn positive(value: i32, what: &str) -> Result<usize, Refusal> {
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
    Ok(words::stop_words(params, "stopwords", ignore_case)?
        .unwrap_or_else(|| Words::new(ENGLISH_STOP_WORDS, ignore_case)))
}

fn keep(params: &Params) -> Result<Words, Refusal> {
    let both = params.list("keep_words").is_some() && params.string("keep_words_path").is_some();
    let words = if both {
        None
    } else {
        params.lines("keep_words")?
    };
    let words = words.ok_or_else(|| {
        IndexError::illegal_argument(
            "keep requires either `keep_words` or `keep_words_path` to be configured",
        )
    })?;
    Ok(Words::new(
        words::of_lines(words),
        params.flag("keep_words_case", false)?,
    ))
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
    let articles = words::listed(params, "articles")?.ok_or_else(|| {
        IndexError::illegal_argument(
            "elision filter requires [articles] or [articles_path] setting",
        )
    })?;
    Ok(Words::new(articles, params.flag("articles_case", false)?))
}

fn marker(params: &Params) -> Result<Filter, Refusal> {
    let ignore_case = params.flag("ignore_case", false)?;
    if let Some(pattern) = params.string("keywords_pattern") {
        let words = ["keywords", "keywords_path"];
        if words.iter().any(|name| params.string(name).is_some()) {
            return Err(IndexError::illegal_argument(
                "cannot specify both `keywords_pattern` and `keywords` or `keywords_path`",
            )
            .into());
        }
        return Ok(Filter::MarkPattern(JavaRegex::whole(&pattern)?));
    }
    let words = params.lines("keywords")?.ok_or_else(|| {
        IndexError::illegal_argument(
            "keyword filter requires either `keywords`, `keywords_path`, or `keywords_pattern` to be configured",
        )
    })?;
    Ok(Filter::Mark(Words::new(
        words::of_lines(words),
        ignore_case,
    )))
}

/// `pattern_capture`.
fn captures(name: &str, params: &Params) -> Result<Filter, Refusal> {
    let patterns = params.list("patterns").ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "required setting 'patterns' is missing for token filter [{name}]"
        ))
    })?;
    Ok(Filter::Captures {
        patterns: patterns
            .iter()
            .map(|pattern| JavaRegex::new(pattern, ""))
            .collect::<Result<_, _>>()?,
        original: params.flag("preserve_original", true)?,
    })
}

/// `common_grams`.
fn common(params: &Params) -> Result<Filter, Refusal> {
    let ignore_case = params.flag("ignore_case", false)?;
    let query = params.flag("query_mode", false)?;
    let words = words::stop_words(params, "common_words", ignore_case)?.ok_or_else(|| {
        IndexError::illegal_argument(
            "missing or empty [common_words] or [common_words_path] configuration for common_grams token filter",
        )
    })?;
    Ok(Filter::Common { words, query })
}

/// OpenSearch's error for a name that it no longer takes.
fn renamed(name: &str) -> Refusal {
    let new = if name == "nGram" {
        "ngram"
    } else {
        "edge_ngram"
    };
    Refusal::on_use(format!(
        "The [{name}] token filter name was deprecated in 6.4 and cannot be used in new indices. Please change the \
         filter name to [{new}] instead."
    ))
}

/// `rules` such as `running, ran => run`. Of two for one word the first counts.
fn overrides(params: &Params) -> Result<BTreeMap<String, String>, Refusal> {
    let rules = params.lines("rules")?.ok_or_else(|| {
        IndexError::illegal_argument(
            "stemmer override filter requires either `rules` or `rules_path` to be configured",
        )
    })?;
    let mut stems = BTreeMap::new();
    for (line, rule) in rules {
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

/// `stemmer`, which leaves the words of `stem_exclusion` as they are.
fn with_exclusion(stemmer: Stemmer, params: &Params) -> Result<Filter, Refusal> {
    params.refuse(&["stem_exclusion_path"])?;
    let mut kept = params.list("stem_exclusion").unwrap_or_default();
    kept.retain(|word| word != "_none_");
    Ok(Filter::StemOthers {
        stemmer,
        kept: Words::new(kept, false),
    })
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
