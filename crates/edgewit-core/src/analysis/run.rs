//! Runs an `_analyze` request: picks the analyzer as OpenSearch's `TransportAnalyzeAction` does (a named analyzer,
//! the components the request defines, the field's analyzer, or the default), analyzes each text, and answers the
//! tokens with OpenSearch's offsets (UTF-16), types and positions, or with `explain`'s detail per stage.

use serde_json::{Map, Value, json};

use super::{
    Analyzer, Token,
    filter::Filter,
    request::{Component, Request},
    tokenizer::{MAX_TOKEN_LENGTH, Tokenizer},
};
use crate::{
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings},
};

/// Lucene's `position_increment_gap` of a `text` field and of an analyzer built for a request or an index.
const POSITION_GAP: u32 = 100;
/// The longest token Lucene's tokenizers can be set to emit.
const MAX_TOKEN_LIMIT: i64 = 1_048_576;

/// OpenSearch's tokenizers that Edgewit does not have.
const OPENSEARCH_TOKENIZERS: &[&str] = &[
    "char_group",
    "classic",
    "edge_ngram",
    "ngram",
    "path_hierarchy",
    "pattern",
    "simple_pattern",
    "simple_pattern_split",
    "thai",
    "uax_url_email",
];

/// OpenSearch's token filters that Edgewit does not have.
const OPENSEARCH_FILTERS: &[&str] = &[
    "apostrophe",
    "asciifolding",
    "cjk_bigram",
    "cjk_width",
    "classic",
    "common_grams",
    "conditional",
    "decimal_digit",
    "delimited_payload",
    "dictionary_decompounder",
    "edge_ngram",
    "elision",
    "fingerprint",
    "flatten_graph",
    "hunspell",
    "hyphenation_decompounder",
    "keep_types",
    "keep",
    "keyword_marker",
    "keyword_repeat",
    "kstem",
    "length",
    "limit",
    "min_hash",
    "multiplexer",
    "ngram",
    "pattern_capture",
    "pattern_replace",
    "porter_stem",
    "predicate_token_filter",
    "remove_duplicates",
    "reverse",
    "shingle",
    "snowball",
    "stemmer",
    "stemmer_override",
    "synonym",
    "synonym_graph",
    "trim",
    "truncate",
    "unique",
    "word_delimiter",
    "word_delimiter_graph",
];

/// The analysis an `_analyze` request runs.
#[derive(Debug)]
struct Chain {
    /// The analyzer's name, for one OpenSearch has; `None` for one the request built from components.
    name: Option<String>,
    tokenizer: (String, Tokenizer),
    filters: Vec<(String, Filter)>,
    /// The positions between two texts.
    gap: u32,
    /// The analyzer, when it stems words.
    stems: Option<Analyzer>,
}

/// Answers `request` on an index with `mappings`, or on none.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for an analyzer, tokenizer or filter it does not know or a field that is
/// not text, and a 400 for what Edgewit does not have.
pub fn analyze(request: &Request, mappings: Option<&Mappings>) -> Result<Value, IndexError> {
    let chain = chain(request, mappings)?;
    let texts: Vec<Stages> = request.texts.iter().map(|text| chain.run(text)).collect();
    let last = chain.filters.len();
    if !request.explain {
        let tokens = render(&chain, &texts, request, last, false);
        return Ok(json!({ "tokens": tokens }));
    }
    let detail = match &chain.name {
        Some(name) => json!({
            "custom_analyzer": false,
            "analyzer": {"name": name, "tokens": render(&chain, &texts, request, last, true)},
        }),
        None => json!({
            "custom_analyzer": true,
            "charfilters": [],
            "tokenizer": {"name": chain.tokenizer.0, "tokens": render(&chain, &texts, request, 0, true)},
            "tokenfilters": chain.filters.iter().enumerate().map(|(at, (name, _))| {
                json!({"name": name, "tokens": render(&chain, &texts, request, at + 1, true)})
            }).collect::<Vec<_>>(),
        }),
    };
    Ok(json!({ "detail": detail }))
}

/// One text's tokens after the tokenizer and after each filter, and the text itself.
struct Stages<'a> {
    text: &'a str,
    stages: Vec<Vec<Token>>,
}

impl Chain {
    fn run<'a>(&self, text: &'a str) -> Stages<'a> {
        let mut stages = vec![self.tokenizer.1.tokenize(text)];
        for (_, filter) in &self.filters {
            let next = filter.apply(stages.last().cloned().unwrap_or_default());
            stages.push(next);
        }
        Stages { text, stages }
    }
}

/// The tokens of stage `stage` (0 for the tokenizer, then one per filter) of every text, numbered across
/// texts as Lucene's `AnalyzeAction` numbers them: each text's positions continue after the last text's, plus the
/// gap, and its offsets after the last text's length plus one.
fn render(
    chain: &Chain,
    texts: &[Stages<'_>],
    request: &Request,
    stage: usize,
    explain: bool,
) -> Vec<Value> {
    let mut out = Vec::new();
    let mut position_base = 0;
    let mut offset_base = 0;
    for text in texts {
        let tokens = &text.stages[stage];
        for token in tokens {
            let mut fields = Map::new();
            fields.insert("token".to_owned(), token.text.clone().into());
            let start = offset_base + utf16_len(&text.text[..token.start]);
            let end = offset_base + utf16_len(&text.text[..token.end]);
            fields.insert("start_offset".to_owned(), start.into());
            fields.insert("end_offset".to_owned(), end.into());
            fields.insert("type".to_owned(), token.kind.into());
            fields.insert(
                "position".to_owned(),
                (position_base + token.position).into(),
            );
            if explain {
                extras(
                    &mut fields,
                    token,
                    request.attributes.as_deref(),
                    chain
                        .stems
                        .map(|stems| stems.is_given_stem(&text.text[token.start..token.end])),
                );
            }
            out.push(Value::Object(fields));
        }
        let count = u32::try_from(text.stages[0].len()).unwrap_or(u32::MAX);
        position_base += count + chain.gap;
        offset_base += utf16_len(text.text) + 1;
    }
    out
}

/// The token attributes `explain` adds, those in `attributes` only when it is given. `keyword` is for an analyzer that
/// stems.
fn extras(
    fields: &mut Map<String, Value>,
    token: &Token,
    attributes: Option<&[String]>,
    keyword: Option<bool>,
) {
    let shown = |name: &str| attributes.is_none_or(|list| list.iter().any(|a| a == name));
    if shown("bytes") {
        let hex: Vec<String> = token
            .text
            .bytes()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        fields.insert("bytes".to_owned(), format!("[{}]", hex.join(" ")).into());
    }
    // Lucene's stemmers read this attribute: whether to leave the word as it is.
    if let Some(keyword) = keyword.filter(|_| shown("keyword")) {
        fields.insert("keyword".to_owned(), keyword.into());
    }
    if shown("positionLength") {
        fields.insert("positionLength".to_owned(), 1.into());
    }
    if shown("termFrequency") {
        fields.insert("termFrequency".to_owned(), 1.into());
    }
}

fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

fn chain(request: &Request, mappings: Option<&Mappings>) -> Result<Chain, IndexError> {
    let indexed = mappings.is_some();
    let index_gap = if indexed { POSITION_GAP } else { 0 };
    if let Some(name) = &request.analyzer {
        return Ok(named(name, analyzer(name, indexed)?, index_gap));
    }
    if request.normalizer.is_some() {
        return Err(not_supported("[normalizer]", "Edgewit has no normalizers"));
    }
    if !request.char_filters.is_empty() {
        return Err(not_supported(
            "[char_filter]",
            "Edgewit has no char filters",
        ));
    }
    if request.tokenizer.is_some() || !request.filters.is_empty() {
        return custom(request, indexed);
    }
    let Some(field) = &request.field else {
        let name = if indexed { "default" } else { "standard" };
        return Ok(named(name, Analyzer::Standard, index_gap));
    };
    let Some(mappings) = mappings else {
        return Err(IndexError::illegal_argument(
            "analysis based on a specific field requires an index",
        ));
    };
    match fields::lookup(mappings, field) {
        None => Ok(named("default", Analyzer::Standard, POSITION_GAP)),
        Some(FieldType::Text(text)) => {
            let analyzer = text.index_analyzer();
            Ok(named(analyzer.name(), analyzer, POSITION_GAP))
        }
        Some(FieldType::Keyword) => Ok(named("keyword", Analyzer::Keyword, 0)),
        Some(_) => Err(IndexError::illegal_argument(format!(
            "Can't process field [{field}], Analysis requests are only supported on tokenized fields"
        ))),
    }
}

fn named(name: &str, analyzer: Analyzer, gap: u32) -> Chain {
    let (tokenizer, filters) = analyzer.parts();
    Chain {
        name: Some(name.to_owned()),
        tokenizer: (tokenizer.name().to_owned(), tokenizer),
        filters: filters
            .into_iter()
            .map(|filter| (filter.name().to_owned(), filter))
            .collect(),
        gap,
        stems: analyzer.stems().then_some(analyzer),
    }
}

fn analyzer(name: &str, indexed: bool) -> Result<Analyzer, IndexError> {
    if Analyzer::opensearch_only(name) {
        return Err(not_supported(
            &format!("analyzer [{name}]"),
            "see the compatibility page",
        ));
    }
    Analyzer::named(name).ok_or_else(|| {
        let scope = if indexed { "" } else { "global " };
        IndexError::illegal_argument(format!("failed to find {scope}analyzer [{name}]"))
    })
}

/// The analyzer the request builds from its tokenizer and filters. Filters without a tokenizer make OpenSearch's
/// custom normalizer: the whole text as one token, through filters that keep it whole.
fn custom(request: &Request, indexed: bool) -> Result<Chain, IndexError> {
    let normalizer = request.tokenizer.is_none();
    let tokenizer = match &request.tokenizer {
        Some(component) => tokenizer(component, indexed)?,
        None => ("keyword".to_owned(), Tokenizer::Keyword),
    };
    let mut filters = Vec::new();
    for component in &request.filters {
        let (name, filter) = filter(component, indexed)?;
        if normalizer && matches!(filter, Filter::Stop { .. }) {
            return Err(IndexError::illegal_argument(format!(
                "Custom normalizer may not use filter [{name}]"
            )));
        }
        filters.push((name, filter));
    }
    Ok(Chain {
        name: None,
        tokenizer,
        filters,
        gap: POSITION_GAP,
        stems: None,
    })
}

/// A component's name for `explain`, its type, and its settings when the request defines it.
type Kind<'a> = (String, &'a str, Option<&'a Map<String, Value>>);

/// A component's name for `explain` and its type: its name, or `__anonymous__<type>` for one the request defines.
fn kind<'a>(component: &'a Component, what: &str) -> Result<Kind<'a>, IndexError> {
    match component {
        Component::Named(name) => Ok((name.clone(), name, None)),
        Component::Anonymous(settings) => {
            let Some(kind) = settings.get("type").and_then(Value::as_str) else {
                let shown: Map<String, Value> = settings
                    .iter()
                    .map(|(key, value)| (key.clone(), setting(value).into()))
                    .collect();
                return Err(IndexError::illegal_argument(format!(
                    "Missing [type] setting for anonymous {what}: {}",
                    Value::Object(shown)
                )));
            };
            Ok((format!("__anonymous__{kind}"), kind, Some(settings)))
        }
    }
}

fn tokenizer(component: &Component, indexed: bool) -> Result<(String, Tokenizer), IndexError> {
    let (name, kind, settings) = kind(component, "tokenizer")?;
    let scoped = indexed && settings.is_none();
    let found = Tokenizer::named(kind)
        .ok_or_else(|| unknown("tokenizer", kind, OPENSEARCH_TOKENIZERS, scoped))?;
    let max = settings
        .and_then(|settings| settings.get("max_token_length"))
        .map(max_token_length)
        .transpose()?;
    let tokenizer = match (found, max) {
        (Tokenizer::Standard(_), Some(max)) if max > MAX_TOKEN_LIMIT => {
            return Err(IndexError::illegal_argument(format!(
                "maxTokenLength may not exceed {MAX_TOKEN_LIMIT}"
            )));
        }
        (Tokenizer::Standard(_), Some(max)) if max <= 0 => {
            return Err(IndexError::illegal_argument(
                "maxTokenLength must be greater than zero",
            ));
        }
        (Tokenizer::Whitespace(_), Some(max)) if max <= 0 || max > MAX_TOKEN_LIMIT => {
            return Err(IndexError::illegal_argument(format!(
                "maxTokenLen must be greater than 0 and less than {MAX_TOKEN_LIMIT} passed: {max}"
            )));
        }
        (Tokenizer::Standard(_), Some(max)) => Tokenizer::Standard(token_length(max)),
        (Tokenizer::Whitespace(_), Some(max)) => Tokenizer::Whitespace(token_length(max)),
        (found, _) => found,
    };
    Ok((name, tokenizer))
}

fn token_length(max: i64) -> usize {
    usize::try_from(max).unwrap_or(MAX_TOKEN_LENGTH)
}

/// `max_token_length` as OpenSearch's settings read an int.
fn max_token_length(value: &Value) -> Result<i64, IndexError> {
    let text = setting(value);
    text.parse::<i32>().map(i64::from).map_err(|_| {
        IndexError::settings(format!(
            "Failed to parse int setting [max_token_length] with value [{text}]"
        ))
        .with_caused_by(IndexError::number_format(&text))
    })
}

fn filter(component: &Component, indexed: bool) -> Result<(String, Filter), IndexError> {
    let (name, kind, settings) = kind(component, "filter")?;
    let scoped = indexed && settings.is_none();
    let mut filter =
        Filter::named(kind).ok_or_else(|| unknown("filter", kind, OPENSEARCH_FILTERS, scoped))?;
    let Some(settings) = settings else {
        return Ok((name, filter));
    };
    if settings.contains_key("language") {
        return Err(not_supported(
            &format!("[{kind}] with [language]"),
            "only the default is",
        ));
    }
    if settings.contains_key("stopwords_path") {
        return Err(not_supported(
            "[stopwords_path]",
            "list the words in [stopwords]",
        ));
    }
    if let Filter::Stop { words, ignore_case } = &mut filter {
        if let Some(value) = settings.get("stopwords") {
            *words = stop_words(value)?;
        }
        if let Some(value) = settings.get("ignore_case") {
            *ignore_case = match setting(value).as_str() {
                "true" => true,
                "false" => false,
                other => {
                    return Err(IndexError::illegal_argument(format!(
                        "Failed to parse value [{other}] as only [true] or [false] are allowed."
                    )));
                }
            };
        }
    }
    Ok((name, filter))
}

/// `stopwords`: a list, `_english_`, `_none_`, or a comma list.
fn stop_words(value: &Value) -> Result<Vec<String>, IndexError> {
    let words: Vec<String> = match value {
        Value::Array(items) => items.iter().map(setting).collect(),
        other => setting(other)
            .split(',')
            .map(|word| word.trim().to_owned())
            .collect(),
    };
    match words.as_slice() {
        [one] if one == "_english_" => Ok(Filter::english_stop_words()),
        [one] if one == "_none_" => Ok(Vec::new()),
        [one] if one.starts_with('_') && one.ends_with('_') => Err(not_supported(
            &format!("stop words [{one}]"),
            "only [_english_] and [_none_] are",
        )),
        _ => Ok(words),
    }
}

/// A setting's value as OpenSearch's flat settings hold it: a string.
fn setting(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

fn unknown(what: &str, name: &str, opensearch: &[&str], scoped: bool) -> IndexError {
    if opensearch.contains(&name) {
        return not_supported(&format!("{what} [{name}]"), "see the compatibility page");
    }
    let scope = if scoped { "" } else { "global " };
    IndexError::illegal_argument(format!("failed to find {scope}{what} under [{name}]"))
}

fn not_supported(what: &str, hint: &str) -> IndexError {
    IndexError::illegal_argument(format!("{what} is not supported by Edgewit: {hint}"))
}

#[cfg(test)]
mod tests;
