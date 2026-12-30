//! Runs an `_analyze` request: picks the analyzer as OpenSearch's `TransportAnalyzeAction` does (a named analyzer,
//! the components the request defines, the field's analyzer, or the default), analyzes each text, and answers the
//! tokens with OpenSearch's offsets (UTF-16), types and positions, or with `explain`'s detail per stage.

use serde_json::{Map, Value, json};

use super::{
    Analyzer, POSITION_GAP, Token,
    budget::MAX_BYTES,
    chain::{Chain, Component},
    char_filter::CharFilter,
    filter::{Filter, defined::Defined},
    kept::Kept,
    offsets::unit_of_byte,
    params::{Params, text as setting},
    refusal::Refusal,
    registry::Analyzers,
    request::{self, Request},
    token::Tokens,
    tokenizer::Tokenizer,
};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, Mappings},
    search::derived,
};

/// OpenSearch's default for `index.analyze.max_token_count`.
pub const MAX_TOKENS: usize = 10_000;

/// The analysis an `_analyze` request runs.
#[derive(Debug)]
struct Analysis {
    chain: Chain,
    /// The analyzer's name; `None` for one that is shown by its components.
    name: Option<String>,
    /// The positions between two texts. OpenSearch has none for components with `explain`.
    gap: i32,
    /// What an index keeps of the tokens.
    kept: Kept,
}

/// Answers `request` on an index with `mappings`, or on none.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for an analyzer, tokenizer or filter it does not know or a field that is
/// not text, and a 400 for what Edgewit does not have.
pub fn analyze(request: &Request, mappings: Option<&Mappings>) -> Result<Value, IndexError> {
    let analysis = analysis(request, mappings)?;
    let texts: Vec<Stages<'_>> = request
        .texts
        .iter()
        .map(|text| Stages::of(&analysis, text, request.explain))
        .collect();
    if texts.iter().any(Stages::is_spent) {
        return Err(IndexError::illegal_argument(format!(
            "the analysis makes more than {} MB of tokens from one text, which is more than Edgewit can hold",
            MAX_BYTES / 1024 / 1024
        )));
    }
    let stages = texts.iter().flat_map(|text| &text.stages);
    if let Some(refused) = stages.into_iter().find_map(|tokens| tokens.refused.clone()) {
        return Err(refused);
    }
    let last = if request.explain {
        analysis.chain.filters.len()
    } else {
        0
    };
    // With `explain`, no filter may make more either.
    let made =
        |stage: usize| -> usize { texts.iter().map(|text| text.stages[stage].list.len()).sum() };
    if (0..=last).any(|stage| made(stage) > request.max_tokens) {
        return Err(IndexError::of(
            ErrorKind::IllegalStateException,
            format!(
                "The number of tokens produced by calling _analyze has exceeded the allowed maximum of [{}]. \
                 This limit can be set by changing the [index.analyze.max_token_count] index level setting.",
                request.max_tokens
            ),
        ));
    }
    let shown = |stage: usize| render(&analysis, &texts, request, stage);
    if !request.explain {
        return Ok(json!({ "tokens": shown(last) }));
    }
    let detail = match &analysis.name {
        Some(name) => json!({
            "custom_analyzer": false,
            "analyzer": {"name": name, "tokens": shown(last)},
        }),
        None => json!({
            "custom_analyzer": true,
            "charfilters": analysis.chain.char_filters.iter().enumerate().map(|(at, filter)| {
                let filtered: Vec<&str> = texts.iter().map(|text| text.filtered[at].as_str()).collect();
                json!({"name": filter.name, "filtered_text": filtered})
            }).collect::<Vec<_>>(),
            "tokenizer": {"name": analysis.chain.tokenizer.name, "tokens": shown(0)},
            "tokenfilters": analysis.chain.filters.iter().enumerate().map(|(at, filter)| {
                json!({"name": filter.name, "tokens": shown(at + 1)})
            }).collect::<Vec<_>>(),
        }),
    };
    Ok(json!({ "detail": detail }))
}

/// One text after each char filter, and its tokens after the tokenizer and after each token filter; without `explain` only
/// those at the end.
struct Stages<'a> {
    filtered: Vec<String>,
    stages: Vec<Tokens<'a>>,
}

impl<'a> Stages<'a> {
    fn of(analysis: &Analysis, text: &'a str, explain: bool) -> Self {
        let chain = &analysis.chain;
        let kept = |mut tokens: Tokens<'a>| {
            tokens.list = analysis.kept.of(tokens.list, tokens.end);
            tokens
        };
        if !explain {
            return Self {
                filtered: Vec::new(),
                stages: vec![kept(chain.run(text))],
            };
        }
        let mut filtered = Vec::new();
        let mut tokens = chain.tokenize(text, |text| filtered.push(text.to_owned()));
        let mut stages = Vec::new();
        for filter in &chain.filters {
            stages.push(tokens.clone());
            filter.part.apply(&mut tokens);
        }
        stages.push(kept(tokens));
        Self { filtered, stages }
    }

    fn is_spent(&self) -> bool {
        self.stages
            .last()
            .is_some_and(|tokens| tokens.budget.is_spent())
    }
}

/// The tokens of stage `stage` (0 for the tokenizer, then one per filter) of every text, numbered across texts as
/// Lucene's `AnalyzeAction` numbers them: each text's positions continue after the last text's, plus the gap, and its
/// offsets after the last text's length plus one.
fn render(
    analysis: &Analysis,
    texts: &[Stages<'_>],
    request: &Request,
    stage: usize,
) -> Vec<Value> {
    let filters = &analysis.chain.filters[..stage];
    // `concatenate_graph` makes new tokens, with none of what was set before.
    let is_new = |filter: &Component<Filter>| matches!(filter.part, Filter::Concatenate(_));
    let filters = || filters[filters.iter().rposition(is_new).unwrap_or(0)..].iter();
    let sets = Sets {
        keyword: filters().any(|filter| filter.part.marks()),
        payload: analysis.chain.tokenizer.part.has_payloads()
            || filters().any(|filter| filter.part.has_payloads()),
        frequency: analysis.chain.tokenizer.part.counts()
            || filters().any(|filter| filter.part.has_frequencies()),
    };
    let mut out = Vec::new();
    let mut position_base = 0_i64;
    let mut offset_base = 0;
    for text in texts {
        let tokens = &text.stages[stage];
        let units = unit_of_byte(tokens.text);
        for token in &tokens.list {
            let mut fields = Map::new();
            fields.insert("token".to_owned(), token.text.clone().into());
            let start = offset_base + units[token.start];
            let end = offset_base + units[token.end];
            fields.insert("start_offset".to_owned(), start.into());
            fields.insert("end_offset".to_owned(), end.into());
            fields.insert("type".to_owned(), token.kind.into());
            let position = position_base + i64::from(token.position);
            fields.insert("position".to_owned(), position.into());
            if token.length > 1 {
                fields.insert("positionLength".to_owned(), token.length.into());
            }
            if request.explain {
                extras(&mut fields, token, request.attributes.as_deref(), &sets);
            }
            out.push(Value::Object(fields));
        }
        position_base += i64::from(tokens.end) + i64::from(analysis.gap);
        offset_base += units[tokens.end_offset] + 1;
    }
    out
}

/// The attributes that a part of the chain sets or reads, which are shown then.
struct Sets {
    keyword: bool,
    payload: bool,
    frequency: bool,
}

/// The token attributes `explain` adds, those in `attributes` only when it is given.
fn extras(
    fields: &mut Map<String, Value>,
    token: &Token,
    attributes: Option<&[String]>,
    sets: &Sets,
) {
    let shown = |name: &str| attributes.is_none_or(|list| list.iter().any(|a| a == name));
    if shown("bytes") {
        fields.insert("bytes".to_owned(), hex(token.text.as_bytes()).into());
    }
    if sets.keyword && shown("keyword") {
        fields.insert("keyword".to_owned(), token.keyword.into());
    }
    if sets.payload && shown("payload") {
        let payload = token.payload.as_deref().map(hex);
        fields.insert("payload".to_owned(), payload.into());
    }
    if shown("positionLength") {
        fields.insert("positionLength".to_owned(), token.length.into());
    }
    if sets.frequency && shown("termFrequency") {
        fields.insert("termFrequency".to_owned(), token.frequency.into());
    }
}

fn hex(bytes: &[u8]) -> String {
    let hex: Vec<String> = bytes.iter().map(|byte| format!("{byte:x}")).collect();
    format!("[{}]", hex.join(" "))
}

fn analysis(request: &Request, mappings: Option<&Mappings>) -> Result<Analysis, IndexError> {
    let indexed = mappings.is_some();
    let analyzers = mappings.map_or_else(Analyzers::builtin, |mappings| mappings.analyzers.clone());
    analyzers.check_files()?;
    if let Some(name) = &request.analyzer {
        let analyzer = analyzer(&analyzers, name, indexed)?;
        return Ok(of(name, &analyzer, indexed));
    }
    if let Some(name) = &request.normalizer {
        let normalizer = analyzers.normalizer(name).ok_or_else(|| {
            IndexError::illegal_argument(format!("failed to find normalizer under [{name}]"))
        })?;
        return Ok(of(name, normalizer.whole(), indexed));
    }
    if request.tokenizer.is_some()
        || !request.filters.is_empty()
        || !request.char_filters.is_empty()
    {
        return Parts {
            analyzers: &analyzers,
            indexed,
        }
        .build(request);
    }
    let Some(field) = &request.field else {
        let name = if indexed { "default" } else { "standard" };
        return Ok(of(name, &analyzers.default_analyzer(), indexed));
    };
    let Some(mappings) = mappings else {
        return Err(IndexError::illegal_argument(
            "analysis based on a specific field requires an index",
        ));
    };
    match fields::lookup(mappings, field) {
        None if derived::is_one(mappings, field) => Err(not_tokenized(field)),
        None => Ok(of("default", &analyzers.default_analyzer(), true)),
        Some(FieldType::Text(text)) => {
            let name = text.analyzer.as_deref().unwrap_or("default");
            Ok(of(name, &text.index_analyzer(), true))
        }
        Some(FieldType::Keyword)
            if let Some(normalizer) = mappings.normalizer(&mappings.target(field)) =>
        {
            Ok(of(normalizer.whole().name(), normalizer.whole(), true))
        }
        Some(FieldType::Keyword) if !mappings.is_version(&mappings.target(field)) => {
            let keyword = analyzer(&Analyzers::builtin(), "keyword", true)?;
            Ok(of("keyword", &keyword, false))
        }
        Some(_) => Err(not_tokenized(field)),
    }
}

fn not_tokenized(field: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "Can't process field [{field}], Analysis requests are only supported on tokenized fields"
    ))
}

/// `analyzer` under `name`; outside an index its texts have no gap between them.
fn of(name: &str, analyzer: &Analyzer, indexed: bool) -> Analysis {
    Analysis {
        chain: analyzer.chain().clone(),
        name: (!analyzer.is_custom()).then(|| name.to_owned()),
        gap: if indexed { analyzer.gap() } else { 0 },
        kept: analyzer.kept(),
    }
}

fn analyzer(analyzers: &Analyzers, name: &str, indexed: bool) -> Result<Analyzer, IndexError> {
    if let Some(analyzer) = analyzers.analyzer(name) {
        return Ok(analyzer);
    }
    let scope = if indexed { "" } else { "global " };
    Err(IndexError::illegal_argument(format!(
        "failed to find {scope}analyzer [{name}]"
    )))
}

/// Where a request's components come from: the index's, or their definition in the request.
struct Parts<'a> {
    analyzers: &'a Analyzers,
    indexed: bool,
}

impl Parts<'_> {
    /// The analyzer the request builds from its char filters, tokenizer and filters. Without a tokenizer it is
    /// OpenSearch's custom normalizer: the whole text as one token, through filters that keep it whole.
    fn build(&self, request: &Request) -> Result<Analysis, IndexError> {
        let normalizer = request.tokenizer.is_none();
        let differences = self.analyzers.differences();
        let tokenizer = match &request.tokenizer {
            Some(component) => self.find(
                component,
                "tokenizer",
                |name| self.analyzers.tokenizer(name),
                |_, kind, params| Tokenizer::define(kind, params, differences.ngrams()),
            )?,
            None => Component::new("keyword", Tokenizer::Keyword),
        };
        let mut chain = Chain {
            char_filters: Vec::new(),
            tokenizer,
            filters: Vec::new(),
        };
        for component in &request.char_filters {
            chain.char_filters.push(self.find(
                component,
                "char_filter",
                |name| self.analyzers.char_filter(name),
                |name, kind, params| Ok(CharFilter::define(name, kind, params)?),
            )?);
        }
        for component in &request.filters {
            let filter = self.find(
                component,
                "filter",
                |name| self.analyzers.filter(name),
                |name, kind, params| Defined::define(name, kind, params, &differences),
            )?;
            let part = filter
                .part
                .finish(&filter.name, &chain, self.analyzers, &[])
                .map_err(|refusal| match refusal {
                    Refusal::Missing { name, .. } => self.unknown("filter", &name),
                    refusal => refusal.into_error(),
                })?;
            let filter = Component::new(filter.name, part);
            if normalizer && !filter.part.normalizes() {
                return Err(IndexError::illegal_argument(format!(
                    "Custom normalizer may not use filter [{}]",
                    filter.name
                )));
            }
            chain.filters.push(filter);
        }
        Ok(Analysis {
            chain,
            name: None,
            gap: if request.explain { 0 } else { POSITION_GAP },
            kept: Kept::default(),
        })
    }

    /// OpenSearch's error for no `what` called `name`.
    fn unknown(&self, what: &str, name: &str) -> IndexError {
        if self.indexed {
            unknown(what, "", name)
        } else if needs_settings(name) {
            IndexError::illegal_argument(
                "Analysis settings required - can't instantiate analysis factory",
            )
        } else {
            unknown(what, "global ", name)
        }
    }

    /// The component that `wanted` names or defines, a `what`.
    fn find<T>(
        &self,
        wanted: &request::Component,
        what: &str,
        named: impl Fn(&str) -> Result<Option<T>, IndexError>,
        define: impl Fn(&str, &str, &Params) -> Result<Option<T>, Refusal>,
    ) -> Result<Component<T>, IndexError> {
        match wanted {
            request::Component::Named(name) => match named(name)? {
                Some(part) => Ok(Component::new(name, part)),
                None => Err(self.unknown(what, name)),
            },
            request::Component::Anonymous(settings) => {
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
                let name = format!("__anonymous__{kind}");
                let part = define(&name, kind, &Params::new(settings))
                    .map_err(Refusal::into_error)?
                    .ok_or_else(|| unknown(what, "global ", kind))?;
                Ok(Component::new(name, part))
            }
        }
    }
}

fn unknown(what: &str, scope: &str, name: &str) -> IndexError {
    IndexError::illegal_argument(format!("failed to find {scope}{what} under [{name}]"))
}

/// Whether OpenSearch has a component `name` only with settings of its own.
fn needs_settings(name: &str) -> bool {
    Defined::needs_settings(name) || CharFilter::needs_settings(name)
}

#[cfg(test)]
mod tests;
