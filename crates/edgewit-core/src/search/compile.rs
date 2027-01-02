//! A parsed [`Query`] made into a tantivy query for one shard, with the index's mappings (ADR 0008). Scores follow
//! OpenSearch 3: a keyword, number, date, `terms`, `range`, `exists` or `ids` match scores its boost (1 by default);
//! a boolean `term` scores BM25 as Lucene computes it; `bool` sums its scoring clauses.

use std::ops::Bound;

use serde_json::Value;
use tantivy::{
    Term,
    fastfield::FastValue,
    query::{
        AllQuery, BooleanQuery, ConstScoreQuery, EmptyQuery, Occur, Query as TantivyQuery,
        TermQuery, TermSetQuery,
    },
    schema::IndexRecordOption,
};

use super::{
    column::{ColumnQuery, Num, Test, among::Among},
    query::Query,
    uncreated,
};
use crate::{
    error::{ErrorKind, IndexError},
    fields::{self, Indexed},
    mapping::FieldType,
    store::FIELDS,
};

pub(super) type Compiled = Box<dyn TantivyQuery>;

/// The tantivy query for `query` on this shard.
///
/// # Errors
///
/// OpenSearch's shard-level errors: `query_shard_exception` for a value its field cannot hold, `parse_exception`
/// for a date that does not parse.
pub fn compile(query: &Query, ctx: &Context<'_>) -> Result<Compiled, IndexError> {
    let rewritten = super::metadata::rewritten(ctx.names, query).map_err(|why| match why.kind {
        ErrorKind::QueryShardException => shard_error(ctx, why.reason),
        _ => uncreated::by(ctx, why),
    })?;
    if let Some(query) = rewritten {
        return compile(&query, ctx);
    }
    super::expensive::check(ctx, query)?;
    if let Some(query) = super::derived::query::compile(ctx, query)? {
        return Ok(query);
    }
    super::unmapped::check_query(ctx, query)?;
    super::unreadable::query(ctx, query)?;
    match ctx.profile {
        Some(profile) => profile.compile(query, ctx),
        None => super::explain::told::compile(query, ctx),
    }
}

/// [`compile`] without a clock on `query` itself.
///
/// # Errors
///
/// Those of [`compile`].
pub fn untimed(query: &Query, ctx: &Context<'_>) -> Result<Compiled, IndexError> {
    Ok(match query {
        Query::MatchAll { boost } => constant(Box::new(AllQuery), *boost),
        Query::Term {
            field,
            value,
            boost,
        } => term(ctx, field, value, *boost)?,
        Query::Terms {
            field,
            values,
            boost,
        } => terms(ctx, field, values, *boost)?,
        Query::InBitmap(query) => super::in_bitmap::compile(ctx, query)?,
        Query::TermsSet(query) => super::covering::compile(ctx, query)?,
        Query::Range(range) => self::range(ctx, range)?,
        Query::Exists { field, boost } => exists::query(ctx, field, *boost)?,
        Query::Ids { values, boost } => {
            let terms = values
                .iter()
                .map(|id| Term::from_field_text(ctx.schema.id, id));
            constant(Box::new(TermSetQuery::new(terms)), *boost)
        }
        Query::Bool(query) => super::boolean::boolean(ctx, query)?,
        Query::Match(query) => super::text::match_query(ctx, query)?,
        Query::MatchPhrase(query) => super::text::match_phrase(ctx, query)?,
        Query::PhrasePrefix(query) => super::phrase_prefix::compile(ctx, query)?,
        Query::ConstantScore { filter, boost } => {
            constant(compile(filter, &ctx.unscored())?, *boost)
        }
        Query::AllFields(query) => compile(query, &ctx.all_fields())?,
        Query::Outside(query) => super::outside::compile(ctx, query)?,
        Query::DisMax {
            queries,
            tie_breaker,
            boost,
        } => super::dis_max::compile(ctx, queries, *tie_breaker, *boost)?,
        Query::MatchNone => Box::new(EmptyQuery),
        Query::Boosting(query) => super::boosting::compile(ctx, query)?,
        Query::FunctionScore(query) => super::function_score::compile(ctx, query)?,
        Query::Geo {
            field,
            shape,
            ignore_unmapped,
            boost,
        } => match fields::lookup(ctx.mappings, field) {
            Some(FieldType::GeoPoint) => column(field, Test::Geo(shape.clone()), *boost),
            Some(FieldType::GeoShape(_)) => {
                constant(super::shape_query::meeting(field, shape), *boost)
            }
            None if *ignore_unmapped => Box::new(EmptyQuery),
            None => {
                let why = format!("failed to find geo field [{field}]");
                return Err(shard_error(ctx, why));
            }
            Some(other) => {
                return Err(shard_error(
                    ctx,
                    format!(
                        "field [{field}] is not a geo_point field, but of type [{}]",
                        other.name()
                    ),
                ));
            }
        },
        Query::Shape(query) => super::shape_query::compile(ctx, query)?,
        Query::MultiMatch(query) => {
            check_boosts(ctx, &query.fields)?;
            super::multi_match::compile(ctx, query)?
        }
        Query::CombinedFields(query) => super::combined_fields::compile(ctx, query)?,
        Query::CommonTerms(query) => compile(&super::common_terms::rewrite(ctx, query)?, ctx)?,
        Query::MoreLikeThis(query) => super::more_like_this::compile(ctx, query)?,
        Query::CombinedWord(query) => super::combined_fields::compile_word(ctx, query)?,
        Query::Blended(query) => super::cross_fields::compile(ctx, query)?,
        Query::Places(query) => super::places::compile(ctx, query)?,
        Query::Spans(query) => super::spans::compile(ctx, query)?,
        Query::TermPattern(query) => super::term_pattern::compile(ctx, query)?,
        Query::Refused(query) => super::refused::compile(ctx, query)?,
        Query::Fuzzy(query) => super::fuzzy::compile(ctx, query)?,
        Query::Knn(query) => super::knn::compile(ctx, query)?,
        Query::RankFeature(query) => super::rank_feature::compile(ctx, query)?,
        Query::NeuralSparse(query) => super::neural_sparse::compile(ctx, query)?,
        Query::DistanceFeature(query) => super::distance_feature::compile(ctx, query)?,
        Query::Script(query) => super::script_query::compile(ctx, query)?,
        Query::ScriptScore(query) => super::script_score::compile(ctx, query)?,
        Query::Ltr(query) => super::ltr::compile(ctx, query)?,
        Query::Nested(query) => super::nested::compile(ctx, query)?,
        Query::QueryString(query) => {
            if query.listed {
                check_boosts(ctx, &query.fields)?;
            }
            compile(&super::query_string::expand(ctx, query)?, ctx)?
        }
        Query::Percolate(query) => super::percolate::compile(ctx, query)?,
        Query::Intervals(query) => super::intervals::compile(ctx, query)?,
        Query::Span(query) => super::span_query::compile::compile(ctx, query)?,
        Query::Related(query) => super::related::compile(ctx, query)?,
        Query::ParentId(query) => super::related::children_of(ctx, query)?,
    })
}

/// Refuses the boost of a field that is no number, which stays in the field's name.
fn check_boosts(ctx: &Context<'_>, fields: &[(String, f32)]) -> Result<(), IndexError> {
    let mut boosts = fields.iter().filter_map(|(name, _)| name.split_once('^'));
    match boosts.next() {
        Some((_, boost)) => Err(uncreated::by(ctx, IndexError::number_format(boost))),
        None => Ok(()),
    }
}

fn constant(query: Compiled, score: f32) -> Compiled {
    Box::new(ConstScoreQuery::new(query, score))
}

pub(super) fn column(path: &str, test: Test, boost: f32) -> Compiled {
    constant(
        Box::new(ColumnQuery {
            root: FIELDS,
            path: path.to_owned(),
            test,
        }),
        boost,
    )
}

/// The `_fields` term of a text at `path`.
#[must_use]
pub fn keyword_term(ctx: &Context<'_>, path: &str, text: &str) -> Term {
    let mut term = Term::from_field_json_path(ctx.schema.fields, path, true);
    term.append_type_and_str(text);
    term
}

/// The `_fields` term of a whole number at `path`. tantivy indexes every number of a JSON field in its inverted
/// index, an integral float as the same `i64` term, so a term's postings hold exactly the documents with a value
/// equal to `n`, as the column test `AnyOf` finds them.
#[must_use]
pub fn number_term<T: FastValue>(ctx: &Context<'_>, path: &str, n: T) -> Term {
    let mut term = Term::from_field_json_path(ctx.schema.fields, path, true);
    term.append_type_and_fast_value(n);
    term
}

/// Documents with a number equal to one of `wanted`: through the postings of their terms when all are whole numbers,
/// which a conjunction can lead with and skip through; otherwise by testing the column.
pub(super) fn numbers_equal(
    ctx: &Context<'_>,
    path: &str,
    wanted: Vec<Num>,
    boost: f32,
) -> Compiled {
    let whole: Option<Vec<Term>> = wanted
        .iter()
        .map(|n| match n {
            Num::Int(n) => Some(number_term(ctx, path, *n)),
            Num::Big(n) => Some(number_term(ctx, path, *n)),
            Num::Float(_) => None,
        })
        .collect();
    match whole.as_deref() {
        Some([term]) => constant(
            Box::new(TermQuery::new(term.clone(), IndexRecordOption::Basic)),
            boost,
        ),
        Some(terms) if !terms.is_empty() => {
            constant(Box::new(TermSetQuery::new(terms.to_vec())), boost)
        }
        _ => column(path, Test::AnyOf(wanted), boost),
    }
}

/// OpenSearch's error for a query value its field cannot hold.
pub(super) fn shard_error(ctx: &Context<'_>, reason: String) -> IndexError {
    IndexError {
        index: Some(ctx.index.to_owned()),
        index_uuid: Some(ctx.uuid.to_owned()),
        ..IndexError::of(ErrorKind::QueryShardException, reason)
    }
}

/// The text of a query value, as Java's `toString` gives it.
pub(super) fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn boolean_value(ctx: &Context<'_>, value: &Value) -> Result<bool, IndexError> {
    match fields::coerce(&FieldType::Boolean, value) {
        // An empty text is `false` in a document only.
        Some(Indexed::Bool(flag)) if value.as_str() != Some("") => Ok(flag),
        _ => Err(uncreated::refused(
            ctx,
            format!(
                "Can't parse boolean value [{}], expected [true] or [false]",
                text(value)
            ),
        )),
    }
}

pub(super) fn term(
    ctx: &Context<'_>,
    path: &str,
    value: &Value,
    boost: f32,
) -> Result<Compiled, IndexError> {
    let Some(field) = searched(ctx, path)? else {
        return Ok(Box::new(EmptyQuery));
    };
    Ok(match field {
        FieldType::Text(_) => super::text::term(ctx, path, &text(value), boost),
        FieldType::Keyword if ctx.mappings.is_joined(path) => {
            joined_term(ctx, path, &text(value), boost)
        }
        FieldType::Keyword if ctx.mappings.is_version(path) => {
            version::term(ctx, path, value, boost)
        }
        FieldType::Keyword => {
            let query = keywords(ctx, path, std::slice::from_ref(value));
            constant(query, boost * ctx.mappings.boost(path))
        }
        FieldType::Range(ends) => {
            let boost = boost * ctx.mappings.boost(path);
            ranges::between(ctx, ends, &ranges::around(path, value, boost))?
        }
        FieldType::Ip => ip_term(ctx, path, value, boost)?,
        FieldType::GeoPoint
        | FieldType::GeoShape(_)
        | FieldType::XyPoint
        | FieldType::XyShape(_)
        | FieldType::Knn(_)
        | FieldType::Binary(_)
        | FieldType::Hll(_)
        | FieldType::RankFeature
        | FieldType::RankFeatures
        | FieldType::Percolator => {
            return Err(not_exact(ctx, path, field));
        }
        FieldType::Completion(_) => completion::lines(ctx, path, &[text(value)], boost),
        FieldType::Boolean => {
            let flag = boolean_value(ctx, value)?;
            let score = if ctx.mappings.is_indexed(path) {
                flag::score(ctx, path, flag)
            } else {
                1.0
            };
            let boost = boost * ctx.mappings.boost(path);
            column(path, Test::Bool(flag), score * boost)
        }
        FieldType::Date(_) | FieldType::DateNanos(_) => {
            let lower = date(ctx, field, value, false)?;
            let upper = date(ctx, field, value, true)?;
            column(
                path,
                Test::Between(
                    Bound::Included(Num::Int(lower)),
                    Bound::Included(Num::Int(upper)),
                ),
                boost * ctx.mappings.boost(path),
            )
        }
        FieldType::Object(_) => Box::new(EmptyQuery),
        _ => {
            let wanted = indexed_number(ctx, field, value)?;
            numbers_equal(ctx, path, wanted.into_iter().collect(), boost)
        }
    })
}

/// Documents with `text` in the `join` field at `path`, or in a hidden one of it, scored as Lucene scores a word.
pub(super) fn joined_term(ctx: &Context<'_>, path: &str, text: &str, boost: f32) -> Compiled {
    let term = keyword_term(ctx, path, text);
    let score = flag::of_term(ctx, path, &term, boost);
    let query = TermQuery::new(term, IndexRecordOption::Basic);
    constant(Box::new(query), score)
}

/// Documents with one of `values` in the `keyword` field at `path`.
fn keywords(ctx: &Context<'_>, path: &str, values: &[Value]) -> Compiled {
    let texts = values
        .iter()
        .map(|value| ctx.mappings.normalize(path, text(value)));
    if !ctx.mappings.has_terms(path) {
        return Box::new(Among {
            path: path.to_owned(),
            texts: texts.collect(),
        });
    }
    let mut terms: Vec<Term> = texts.map(|text| keyword_term(ctx, path, &text)).collect();
    if terms.len() == 1 {
        return Box::new(TermQuery::new(terms.remove(0), IndexRecordOption::Basic));
    }
    Box::new(TermSetQuery::new(terms))
}

/// A term on an `ip` field: one address, or every address of a CIDR block.
fn ip_term(
    ctx: &Context<'_>,
    path: &str,
    value: &Value,
    boost: f32,
) -> Result<Compiled, IndexError> {
    let written = text(value);
    if let Some((first, last)) = crate::ip::cidr(&written) {
        let test = Test::Text(Bound::Included(first), Bound::Included(last));
        return Ok(column(path, test, boost));
    }
    let indexed = crate::ip::encode(&written).ok_or_else(|| not_an_ip(ctx, value))?;
    let query = TermQuery::new(keyword_term(ctx, path, &indexed), IndexRecordOption::Basic);
    Ok(constant(Box::new(query), boost))
}

/// OpenSearch's error for a term on a field whose values no term finds.
fn not_exact(ctx: &Context<'_>, path: &str, field: &FieldType) -> IndexError {
    let why = match field {
        FieldType::Binary(_) => "Binary fields do not support searching".to_owned(),
        FieldType::RankFeature | FieldType::RankFeatures => {
            let why = format!("Queries on [{}] fields are not supported", field.name());
            return uncreated::refused(ctx, why);
        }
        FieldType::Hll(_) => {
            return uncreated::refused(ctx, "Term queries are not supported on [hll] fields");
        }
        FieldType::Percolator => {
            "Percolator fields are not searchable directly, use a percolate query instead"
                .to_owned()
        }
        FieldType::Knn(_) => {
            format!("KNN vector do not support exact searching, use KNN queries instead: [{path}]")
        }
        _ => format!(
            "Geometry fields do not support exact searching, use dedicated geometry queries instead: [{path}]"
        ),
    };
    shard_error(ctx, why)
}

/// OpenSearch's error for a query value that is no address.
fn not_an_ip(ctx: &Context<'_>, value: &Value) -> IndexError {
    uncreated::refused(
        ctx,
        format!("'{}' is not an IP string literal.", text(value)),
    )
}

pub(super) fn terms(
    ctx: &Context<'_>,
    path: &str,
    values: &[Value],
    boost: f32,
) -> Result<Compiled, IndexError> {
    super::limits::check_terms(ctx, values.len())?;
    if values.is_empty() {
        return Ok(Box::new(EmptyQuery));
    }
    let Some(field) = searched(ctx, path)? else {
        return Ok(Box::new(EmptyQuery));
    };
    Ok(match field {
        FieldType::Keyword => constant(keywords(ctx, path, values), boost),
        FieldType::Text(_) => {
            let terms = values.iter().map(|value| {
                let mut term = Term::from_field_json_path(ctx.schema.text, path, true);
                term.append_type_and_str(&text(value));
                term
            });
            constant(Box::new(TermSetQuery::new(terms)), boost)
        }
        FieldType::GeoPoint
        | FieldType::GeoShape(_)
        | FieldType::XyPoint
        | FieldType::XyShape(_)
        | FieldType::Knn(_)
        | FieldType::Binary(_)
        | FieldType::Hll(_)
        | FieldType::RankFeature
        | FieldType::RankFeatures
        | FieldType::Percolator => {
            return Err(not_exact(ctx, path, field));
        }
        FieldType::Completion(_) => {
            let lines: Vec<String> = values.iter().map(text).collect();
            completion::lines(ctx, path, &lines, boost)
        }
        FieldType::Boolean => {
            let flags = values.iter().map(|value| boolean_value(ctx, value));
            let flags = flags.collect::<Result<Vec<_>, _>>()?;
            if flags.contains(&!flags[0]) {
                exists(ctx, path, boost)
            } else {
                term(ctx, path, &flags[0].into(), boost)?
            }
        }
        FieldType::Date(_) | FieldType::DateNanos(_) | FieldType::Ip | FieldType::Range(_) => {
            let clauses = values
                .iter()
                .map(|value| Ok((Occur::Should, term(ctx, path, value, 1.0)?)))
                .collect::<Result<Vec<_>, IndexError>>()?;
            constant(Box::new(BooleanQuery::new(clauses)), boost)
        }
        FieldType::Object(_) => Box::new(EmptyQuery),
        _ => {
            let wanted = values
                .iter()
                .filter_map(|value| indexed_number(ctx, field, value).transpose())
                .collect::<Result<Vec<_>, _>>()?;
            numbers_equal(ctx, path, wanted, boost)
        }
    })
}

pub mod access;
pub mod completion;
mod context;
mod date;
mod exists;
pub(super) mod flag;
mod number;
mod range;
pub mod ranges;
pub mod tested;
mod version;

use access::searched;
pub use context::{Context, Place};
use date::date;
pub(super) use date::dated;
use exists::exists;
pub(super) use exists::{in_every_document, leaves};
use number::indexed_number;
pub use number::is_in_range;
use range::range;

#[cfg(test)]
mod tests;
