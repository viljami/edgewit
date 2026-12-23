//! Lucene's built-in analyzers as OpenSearch names them: with their defaults, or with the settings of an index.
//! <https://docs.opensearch.org/3.10/analyzers/supported-analyzers/index/>

use std::{collections::HashMap, sync::LazyLock};

use super::{
    Analyzer,
    chain::{Chain, Component},
    filter::{
        ENGLISH_STOP_WORDS, Filter, Lowercase, define,
        words::{Words, stop_words},
    },
    language::Language,
    params::{Params, not_supported},
    refusal::Refusal,
    tokenizer::{self, Tokenizer},
};
use crate::java_regex::JavaRegex;

/// OpenSearch's other built-in analyzer, which Edgewit does not have.
const OPENSEARCH_ONLY: [&str; 1] = ["snowball"];

/// The names of the analyzers that are not for one language.
const GENERAL: [&str; 7] = [
    "standard",
    "simple",
    "whitespace",
    "keyword",
    "stop",
    "pattern",
    "fingerprint",
];

/// Every built-in analyzer with its defaults, by name.
static ALL: LazyLock<HashMap<&'static str, Analyzer>> = LazyLock::new(|| {
    GENERAL
        .into_iter()
        .chain(Language::ALL.into_iter().map(Language::name))
        .filter_map(|name| {
            let analyzer = define(name, name, &Params::default()).ok()??;
            Some((name, analyzer))
        })
        .collect()
});

/// The built-in analyzer that OpenSearch names `name`.
#[must_use]
pub fn named(name: &str) -> Option<Analyzer> {
    ALL.get(name).cloned()
}

/// Whether `name` is one of OpenSearch's built-in analyzers that Edgewit does not have.
#[must_use]
pub fn opensearch_only(name: &str) -> bool {
    OPENSEARCH_ONLY.contains(&name)
}

/// The analyzer `name` that is the built-in one `kind` with the settings `params`; `None` when there is no such one.
///
/// # Errors
///
/// OpenSearch's error for settings it refuses, and Edgewit's for an analyzer or a setting that only OpenSearch has.
pub fn define(name: &str, kind: &str, params: &Params) -> Result<Option<Analyzer>, Refusal> {
    if opensearch_only(kind) {
        return Err(
            not_supported(&format!("analyzer [{kind}]"), "see the compatibility page").into(),
        );
    }
    let stop = |default: Words| -> Result<Filter, Refusal> {
        Ok(Filter::Stop(
            stop_words(params, "stopwords", false)?.unwrap_or(default),
        ))
    };
    let lowercase = || Filter::Lowercase(Lowercase::Any);
    // What a pattern goes through when it is not what the filters do.
    let mut normalizers = None;
    let mut char_filters = Vec::new();
    let (tokenizer, mut filters) = match kind {
        "standard" => (
            Tokenizer::Standard(tokenizer::standard_length(params)?),
            vec![lowercase(), stop(Words::default())?],
        ),
        "simple" | "stop" => {
            normalizers = Some(vec![lowercase()]);
            let filters = if kind == "stop" {
                vec![stop(Words::new(ENGLISH_STOP_WORDS, false))?]
            } else {
                Vec::new()
            };
            (Tokenizer::Lowercase, filters)
        }
        "whitespace" => (
            Tokenizer::Whitespace(tokenizer::MAX_TOKEN_LENGTH),
            Vec::new(),
        ),
        "keyword" => (Tokenizer::Keyword, Vec::new()),
        "pattern" => {
            let pattern = params
                .string("pattern")
                .unwrap_or_else(|| r"\W+".to_owned());
            let regex = JavaRegex::new(&pattern, &params.string("flags").unwrap_or_default())?;
            let mut filters = Vec::new();
            if params.flag("lowercase", true)? {
                filters.push(lowercase());
            }
            filters.push(stop(Words::default())?);
            (
                Tokenizer::Pattern(tokenizer::pattern::Pattern::split(regex)),
                filters,
            )
        }
        "fingerprint" => {
            normalizers = Some(Vec::new());
            (
                Tokenizer::Standard(tokenizer::MAX_TOKEN_LENGTH),
                vec![
                    lowercase(),
                    Filter::AsciiFolding,
                    stop(Words::default())?,
                    define::fingerprint(params)?,
                ],
            )
        }
        _ => {
            let Some(language) = Language::ALL.into_iter().find(|known| known.name() == kind)
            else {
                return Ok(None);
            };
            char_filters = language.char_filters();
            params.refuse(&["stem_exclusion_path"])?;
            let unstemmed = params.list("stem_exclusion").unwrap_or_default();
            (
                language.tokenizer(),
                language.filters(
                    stop_words(params, "stopwords", false)?,
                    Words::new(unstemmed, false),
                ),
            )
        }
    };
    filters.retain(|filter| !matches!(filter, Filter::Stop(words) if words.is_empty()));
    let chain = Chain {
        char_filters: unnamed(char_filters.clone()),
        tokenizer: Component::new("", tokenizer),
        filters: unnamed(filters),
    };
    let patterns = normalizers.map(|filters| Chain {
        char_filters: unnamed(char_filters),
        tokenizer: Component::new("", Tokenizer::Keyword),
        filters: unnamed(filters),
    });
    Ok(Some(Analyzer::new(name, chain, patterns)))
}

fn unnamed<T>(parts: Vec<T>) -> Vec<Component<T>> {
    parts
        .into_iter()
        .map(|part| Component::new("", part))
        .collect()
}
