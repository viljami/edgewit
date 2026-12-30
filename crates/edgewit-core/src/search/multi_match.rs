//! `multi_match` (spec §5 M8, ADR 0011): one query text over several fields, each searched as `match` or
//! `match_phrase` and combined as Lucene's `DisjunctionMaxQuery`.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/multi-match/>

use serde_json::Value;
use tantivy::query::EmptyQuery;

use super::{
    compile::{Compiled, Context},
    cross_fields,
    dis_max::DisMax,
    full_text::{
        LongSynonyms, Match, MatchPhrase, Operator, flag, long_synonyms, no_null, operator, scalar,
        slop, text, zero_terms,
    },
    fuzzy, given,
    phrase_prefix::{MAX_EXPANSIONS, PhrasePrefix},
    query::{Bool, Query, boost, not_negative, object, unsupported},
    refused::Refused,
    source::glob,
};
use crate::{
    error::IndexError,
    fields, java_hash, java_number,
    json_tree::{Kind, Node},
    mapping::Mappings,
};

/// How `multi_match` searches each field and combines them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Type {
    /// `match` per field; the best field's score, plus `tie_breaker` (0) times the others'.
    #[default]
    BestFields,
    /// `match` per field; the fields' scores summed (`tie_breaker` 1).
    MostFields,
    /// `match_phrase` per field, combined as `best_fields`.
    Phrase,
    /// `match_phrase_prefix` per field, combined as `best_fields`.
    PhrasePrefix,
    /// `match_bool_prefix` per field, combined as `most_fields`.
    BoolPrefix,
    /// The fields searched as if they were one (see [`cross_fields`]).
    CrossFields,
}

impl Type {
    /// Its name in the request.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::BestFields => "best_fields",
            Self::MostFields => "most_fields",
            Self::Phrase => "phrase",
            Self::PhrasePrefix => "phrase_prefix",
            Self::BoolPrefix => "bool_prefix",
            Self::CrossFields => "cross_fields",
        }
    }

    /// Whether it looks for the words side by side.
    #[must_use]
    pub fn is_phrase(self) -> bool {
        matches!(self, Self::Phrase | Self::PhrasePrefix)
    }

    /// How much the fields that do not score best add to the score, unless the query says.
    #[must_use]
    pub fn tie_breaker(self) -> f32 {
        match self {
            Self::MostFields | Self::BoolPrefix => 1.0,
            _ => 0.0,
        }
    }
}

/// A `multi_match` query.
#[derive(Debug, Clone, PartialEq)]
pub struct MultiMatch {
    pub query: Value,
    /// Field names or patterns (`title*`, `*`) and their boosts; empty for every field.
    pub fields: Vec<(String, f32)>,
    pub kind: Type,
    pub tie_breaker: Option<f32>,
    pub operator: Operator,
    pub minimum_should_match: Option<String>,
    pub analyzer: Option<String>,
    pub slop: u32,
    pub zero_terms_all: bool,
    /// As given; `None` is lenient when the fields include `*`.
    pub lenient: Option<bool>,
    /// How each word finds the terms near it; `None` finds the word itself.
    pub fuzzy: Option<fuzzy::Options>,
    /// `auto_generate_synonyms_phrase_query`: the words of a synonym of several must stand side by side.
    pub long_synonyms: LongSynonyms,
    /// How many terms the last word of a `phrase_prefix` may stand for.
    pub max_expansions: usize,
    pub boost: f32,
}

/// Parses `{"multi_match": {"query": "text", "fields": ["title^2", "body"], ...}}`.
///
/// # Errors
///
/// OpenSearch's errors for a missing query text, an unknown parameter or type, and numbers that do not parse;
/// Edgewit's own `parsing_exception` for the types it does not have.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let mut parsed = MultiMatch {
        query: Value::Null,
        fields: Vec::new(),
        kind: Type::BestFields,
        tie_breaker: None,
        operator: Operator::Or,
        minimum_should_match: None,
        analyzer: None,
        slop: 0,
        zero_terms_all: false,
        lenient: None,
        fuzzy: None,
        long_synonyms: LongSynonyms::Phrases,
        max_expansions: MAX_EXPANSIONS,
        boost: 1.0,
    };
    let mut fuzzy = fuzzy::Params::default();
    let mut unfit = None;
    for param in object("multi_match", body)? {
        let value = no_null("multi_match", param)?;
        match param.name.as_str() {
            "query" => parsed.query = scalar("multi_match", param)?.to_value(),
            "fields" => parsed.fields = field_list("multi_match", value)?,
            "type" => parsed.kind = kind(value)?,
            "tie_breaker" => parsed.tie_breaker = Some(given::float(value)?),
            "operator" => parsed.operator = operator(value)?,
            "minimum_should_match" => parsed.minimum_should_match = Some(text(value)),
            "analyzer" => parsed.analyzer = Some(text(value)),
            "slop" => {
                parsed.slop = slop("multi_match", value)?;
                if parsed.slop > 0 {
                    unfit = Some("slop");
                }
            }
            "zero_terms_query" => parsed.zero_terms_all = zero_terms(value)?,
            "lenient" => parsed.lenient = Some(flag(value)?),
            "boost" => parsed.boost = boost("multi_match", value)?,
            "cutoff_frequency" => {
                given::float(value)?;
                unfit = Some("cutoff_frequency");
            }
            "auto_generate_synonyms_phrase_query" => parsed.long_synonyms = long_synonyms(value)?,
            "_name" => {}
            _ if fuzzy.set("multi_match", param)? => {}
            _ => return Err(unsupported("multi_match", param)),
        }
    }
    if parsed.query.is_null() {
        return Err(IndexError::parsing(
            "No text specified for multi_match query",
            body.end,
        ));
    }
    let refused = fuzzy.refused().or_else(|| too_high(parsed.tie_breaker));
    parsed.max_expansions = fuzzy.max_expansions();
    parsed.fuzzy = fuzzy.finish("multi_match")?;
    let unfit = match unfit {
        _ if parsed.fuzzy.is_some()
            && (parsed.kind.is_phrase() || parsed.kind == Type::CrossFields) =>
        {
            "Fuzziness"
        }
        Some("slop") if parsed.kind == Type::BoolPrefix => "[slop]",
        Some(_) if parsed.kind == Type::BoolPrefix => "[cutoff_frequency]",
        _ => {
            return Ok(match refused {
                Some(reason) => Refused::query(None, reason),
                None => Query::MultiMatch(parsed),
            });
        }
    };
    Err(IndexError::parsing(
        format!("{unfit} not allowed for type [{}]", parsed.kind.name()),
        body.end,
    ))
}

/// What Lucene says of a `tie_breaker` that is none.
pub(super) fn too_high(tie_breaker: Option<f32>) -> Option<String> {
    let is_one = tie_breaker.is_none_or(|share| (0.0..=1.0).contains(&share));
    (!is_one).then(|| "tieBreakerMultiplier must be in [0, 1]".to_owned())
}

/// `fields`: one name or a list, each `name` or `name^boost`. A repeated name keeps its last boost.
///
/// # Errors
///
/// OpenSearch's for a boost that is no number, or below 0.
pub(super) fn field_list(query: &str, node: &Node) -> Result<Vec<(String, f32)>, IndexError> {
    let nodes = match &node.kind {
        Kind::Array(items) => items.as_slice(),
        _ => std::slice::from_ref(node),
    };
    let mut fields = Vec::new();
    for node in nodes {
        weigh(query, &text(node), &mut fields).map_err(|error| error.read_until(node.pos))?;
    }
    Ok(fields)
}

/// The fields that `names` write with their boosts.
///
/// # Errors
///
/// OpenSearch's for a boost that is no number, or below zero.
pub(super) fn weighted(query: &str, names: Vec<String>) -> Result<Vec<(String, f32)>, IndexError> {
    let mut fields = Vec::new();
    for name in names {
        weigh(query, &name, &mut fields)?;
    }
    Ok(fields)
}

/// Adds the field that `name` writes with its boost to `fields`.
fn weigh(query: &str, name: &str, fields: &mut Vec<(String, f32)>) -> Result<(), IndexError> {
    let before = |name: &str| fields.iter().position(|(other, _)| other == name);
    let (name, at, weight) = if let Some((name, weight)) = name.split_once('^') {
        let weight = weight.parse().map_err(|_| java_number::refusal(weight))?;
        (name, before(name), not_negative(query, weight)?)
    } else {
        let at = before(name);
        // The query strings multiply by the weight from before when this one is bare.
        let kept = at.filter(|_| query != "multi_match");
        let weight = kept.map_or(1.0, |at| fields[at].1);
        (name, at, weight)
    };
    if let Some(at) = at {
        fields.remove(at);
    }
    fields.push((name.to_owned(), weight));
    Ok(())
}

/// The `type` of a query.
pub(super) fn kind(node: &Node) -> Result<Type, IndexError> {
    let name = text(node);
    match name.as_str() {
        "best_fields" => Ok(Type::BestFields),
        "most_fields" => Ok(Type::MostFields),
        "phrase" => Ok(Type::Phrase),
        "phrase_prefix" => Ok(Type::PhrasePrefix),
        "bool_prefix" => Ok(Type::BoolPrefix),
        "cross_fields" => Ok(Type::CrossFields),
        _ => Err(IndexError::parse(format!(
            "failed to parse [multi_match] query type [{name}]. unknown type."
        ))
        .read_at(node.pos)),
    }
}

/// The fields `query` searches on a shard, with their boosts: patterns expanded over the mapped fields, and the
/// boosts of a field matched more than once multiplied, as OpenSearch's `QueryParserHelper` does.
fn resolve(mappings: &Mappings, query: &MultiMatch) -> Vec<(String, f32)> {
    expand(mappings, &query.fields)
}

/// `patterns` (every field when empty) expanded over the mapped fields, with their boosts, in the order of OpenSearch's
/// `HashMap`: it decides which field an error names, and whose analyzer fields searched as one use. An alias gives the
/// field it stands for, a second time when that field is named too.
pub(super) fn expand(mappings: &Mappings, patterns: &[(String, f32)]) -> Vec<(String, f32)> {
    let all = [("*".to_owned(), 1.0)];
    let patterns = if patterns.is_empty() {
        &all[..]
    } else {
        patterns
    };
    let mut patterns: Vec<&(String, f32)> = patterns.iter().collect();
    patterns.sort_by(|(a, _), (b, _)| a.cmp(b));
    let leaves = fields::leaves(mappings);
    // As in OpenSearch, a pattern reaches the metadata fields too, but `*` is every mapped field.
    let metadata = fields::METADATA.map(str::to_owned);
    let mut resolved: Vec<(String, f32)> = Vec::new();
    for (pattern, weight) in patterns {
        let names: Vec<&str> = if pattern.contains('*') {
            leaves
                .iter()
                .chain(metadata.iter().filter(|_| pattern != "*"))
                .chain(mappings.derived.keys())
                .map(String::as_str)
                .filter(|leaf| glob(pattern, leaf))
                .collect()
        } else {
            vec![pattern.as_str()]
        };
        for name in names.iter().copied() {
            // A pattern that names a field and its alias has the field twice.
            let target = &*mappings.target(name);
            let name = if names.contains(&target) {
                target
            } else {
                name
            };
            match resolved.iter_mut().find(|(other, _)| other == name) {
                Some((_, boost)) => *boost *= weight,
                None => resolved.push((name.to_owned(), *weight)),
            }
        }
    }
    java_hash::in_map_order(&mut resolved, |(name, _)| name);
    for (name, _) in &mut resolved {
        *name = mappings.target(name).into_owned();
    }
    resolved
}

/// Whether `query` is lenient: as given, or when its fields include `*`.
pub(super) fn lenient(query: &MultiMatch) -> bool {
    query
        .lenient
        .unwrap_or(query.fields.is_empty() || query.fields.iter().any(|(name, _)| name == "*"))
}

/// The `match` that `query` runs on `field`, boosted by the field's boost.
pub(super) fn field_match(query: &MultiMatch, field: &str, weight: f32) -> Match {
    Match {
        operator: query.operator,
        minimum_should_match: query.minimum_should_match.clone(),
        analyzer: query.analyzer.clone(),
        zero_terms_all: query.zero_terms_all,
        lenient: lenient(query),
        fuzzy: query.fuzzy,
        last_is_prefix: query.kind == Type::BoolPrefix,
        long_synonyms: query.long_synonyms,
        boost: query.boost * weight,
        ..Match::new(field, query.query.clone())
    }
}

/// The query `query` runs on `field`, boosted by `boost`.
fn field_query(query: &MultiMatch, field: &str, boost: f32) -> Query {
    match query.kind {
        Type::Phrase => Query::MatchPhrase(MatchPhrase {
            field: field.to_owned(),
            lenient: lenient(query),
            query: query.query.clone(),
            slop: query.slop,
            analyzer: query.analyzer.clone(),
            zero_terms_all: query.zero_terms_all,
            boost,
        }),
        Type::PhrasePrefix => Query::PhrasePrefix(PhrasePrefix {
            field: field.to_owned(),
            query: super::compile::text(&query.query),
            slop: query.slop,
            max_expansions: query.max_expansions,
            analyzer: query.analyzer.clone(),
            zero_terms_all: query.zero_terms_all,
            lenient: lenient(query),
            boost,
        }),
        Type::BestFields | Type::MostFields | Type::BoolPrefix | Type::CrossFields => {
            Query::Match(Match {
                boost,
                ..field_match(query, field, 1.0)
            })
        }
    }
}

/// With a `tie_breaker` of 1 (`most_fields`' default), OpenSearch sums the fields in a `bool` instead of a
/// `dis_max`, which Lucene's rewrite may then inline into a parent `bool`: the per-field queries as `should`
/// clauses, with the query's own boost on the `bool`.
#[must_use]
pub fn as_bool(ctx: &Context<'_>, query: &MultiMatch) -> Option<Bool> {
    let tie_breaker = query.tie_breaker.unwrap_or(query.kind.tie_breaker());
    let summed = tie_breaker.to_bits() == 1.0_f32.to_bits() && query.kind != Type::CrossFields;
    let fields = resolve(ctx.mappings, query);
    (summed && fields.len() > 1).then(|| Bool {
        should: fields
            .iter()
            .map(|(field, weight)| field_query(query, field, *weight))
            .collect(),
        boost: query.boost,
        ..Bool::default()
    })
}

/// `query` as the queries it stands for, or `None` when it has an error.
pub(super) fn as_queries(ctx: &Context<'_>, query: &MultiMatch) -> Option<Query> {
    if let Some(name) = &query.analyzer {
        super::text::named_analyzer(ctx, "multi_match", "analyzer", name).ok()?;
    }
    if let Some(summed) = as_bool(ctx, query) {
        return Some(Query::Bool(summed));
    }
    let mut queries = queries(ctx.mappings, query);
    if queries.len() <= 1 {
        return Some(queries.pop().unwrap_or(Query::MatchNone));
    }
    Some(Query::DisMax {
        queries,
        tie_breaker: query.tie_breaker.unwrap_or(0.0),
        boost: 1.0,
    })
}

/// The queries `query` takes the best of, one per resolved field, or one for all of `cross_fields`.
pub(super) fn queries(mappings: &Mappings, query: &MultiMatch) -> Vec<Query> {
    if query.kind == Type::CrossFields {
        return vec![cross_fields::rewrite(mappings, query)];
    }
    let each = each_field(mappings, query).into_iter();
    each.map(|(_, query)| query).collect()
}

/// The fields that `query` looks into, each with its query.
pub(super) fn each_field(mappings: &Mappings, query: &MultiMatch) -> Vec<(String, Query)> {
    let fields = resolve(mappings, query).into_iter();
    fields
        .map(|(field, weight)| {
            let on_field = field_query(query, &field, query.boost * weight);
            (field, on_field)
        })
        .collect()
}

/// `query` on a shard: one query per resolved field, combined by their best score, or summed (`as_bool`).
///
/// # Errors
///
/// Those of `match` and `match_phrase` on each field.
pub fn compile(ctx: &Context<'_>, query: &MultiMatch) -> Result<Compiled, IndexError> {
    if let Some(name) = &query.analyzer {
        super::text::named_analyzer(ctx, "multi_match", "analyzer", name)?;
    }
    if let Some(summed) = as_bool(ctx, query) {
        return super::boolean::boolean(ctx, &summed);
    }
    let mut queries = queries(ctx.mappings, query)
        .iter()
        .map(|query| super::compile::compile(query, ctx))
        .collect::<Result<Vec<_>, _>>()?;
    if queries.len() <= 1 {
        return Ok(queries.pop().unwrap_or_else(|| Box::new(EmptyQuery)));
    }
    Ok(Box::new(DisMax {
        queries,
        tie_breaker: query.tie_breaker.unwrap_or(0.0),
        boost: 1.0,
    }))
}

/// The `match` a `multi_match` is when it resolves to one field with no boost, for a parent `bool` to inline as
/// Lucene does.
#[must_use]
pub fn single_match(ctx: &Context<'_>, query: &MultiMatch) -> Option<Match> {
    if query.kind.is_phrase() || query.kind == Type::CrossFields {
        return None;
    }
    match resolve(ctx.mappings, query).as_slice() {
        [(field, weight)] => Some(field_match(query, field, *weight)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
