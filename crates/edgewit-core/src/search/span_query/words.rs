//! The words that the query of a `span_multi` stands for.

use tantivy::schema::Field;

use super::{Like, shown};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, Mappings},
    search::{
        compile::{self, Context, access::searched, keyword_term, shard_error},
        derived, expensive, fuzzy,
        limits::max_clauses,
        normalized, places,
        rewrite::Method,
        term_pattern::{Kind, Matcher},
        text::text_term,
        uncreated,
    },
    stop::Pace,
};

impl Like {
    /// The start of a word that the field has in its index, and where: `index_prefixes` of a prefix.
    #[must_use]
    pub fn kept_start(&self, mappings: &Mappings) -> Option<(String, &str)> {
        let Self::Pattern(query) = self else {
            return None;
        };
        let (path, lengths) = places::starts_of(mappings, &query.field)?;
        let is_kept =
            query.kind == Kind::Prefix && lengths.contains(&query.value.encode_utf16().count());
        is_kept.then_some((path, &*query.value))
    }
}

/// The words of `like` in its field, of which there may not be more than a query may have clauses.
///
/// # Errors
///
/// OpenSearch's for a field whose values are no words, and Lucene's for too many of them.
pub fn of(ctx: &Context<'_>, like: &Like) -> Result<Vec<String>, IndexError> {
    let path = like.field();
    let is_prefix = matches!(like, Like::Pattern(query) if query.kind == Kind::Prefix);
    if !is_prefix {
        expensive::check(ctx, &like.query())?;
    }
    let mapped = searched(ctx, path)?;
    let failed = |why: &str| uncreated::refused(ctx, why);
    let refuse = |kind: &str| {
        failed(&format!(
            "Can only use span prefix queries on text fields - not on [{path}] which is of type [{kind}]"
        ))
    };
    let matcher = match (like, mapped) {
        (_, None) if is_prefix && derived::is_one(ctx.mappings, path) => {
            return Err(refuse("derived"));
        }
        (_, None | Some(FieldType::Object(_))) => return Ok(Vec::new()),
        (Like::Refused(_), Some(_)) => {
            compile::compile(&like.query(), ctx)?;
            return Ok(Vec::new());
        }
        (Like::Pattern(query), Some(field)) if query.kind == Kind::Prefix => {
            if !matches!(field, FieldType::Text(_)) {
                return Err(refuse(ctx.mappings.type_name(path, field)));
            }
            // As in OpenSearch, which leaves out `case_insensitive` here.
            let mut query = query.clone();
            query.case_insensitive = false;
            Matcher::new(&query).map_err(|why| failed(&why))?
        }
        (_, Some(_)) if ctx.mappings.is_wildcard(path) => {
            let why = "org.opensearch.index.mapper.WildcardFieldMapper$WildcardMatchingQuery";
            return Err(failed(&unlike(why)));
        }
        (Like::Pattern(query), Some(FieldType::Text(_) | FieldType::Keyword)) => {
            Matcher::new(&normalized::pattern(ctx.mappings, query)).map_err(|why| failed(&why))?
        }
        (Like::Range(range), Some(FieldType::Text(_))) => {
            let (low, high) = range.texts();
            Matcher::between(low, high)
        }
        (Like::Range(range), Some(field)) => {
            // One that cannot be asked at all fails with its own error.
            compile::compile(&crate::search::query::Query::Range(range.clone()), ctx)?;
            let class = match field {
                FieldType::Keyword => "org.apache.lucene.search.IndexOrDocValuesQuery",
                _ => "org.opensearch.search.approximate.ApproximateScoreQuery",
            };
            return Err(failed(&unlike(class)));
        }
        (Like::Fuzzy(query), Some(_)) => {
            return fuzzy::words(ctx, query);
        }
        // Refuses the type of the field.
        (Like::Pattern(_), Some(_)) => {
            compile::compile(&like.query(), ctx)?;
            return Ok(Vec::new());
        }
    };
    let (field, base) = if matches!(mapped, Some(FieldType::Text(_))) {
        (ctx.schema.text, text_term(ctx, path, ""))
    } else {
        (ctx.schema.fields, keyword_term(ctx, path, ""))
    };
    matching(ctx, field, base.serialized_value_bytes(), &matcher, like)
}

fn matching(
    ctx: &Context<'_>,
    field: Field,
    base: &[u8],
    matcher: &Matcher,
    like: &Like,
) -> Result<Vec<String>, IndexError> {
    let best = match like {
        Like::Pattern(query) => query.rewrite.and_then(Method::best),
        _ => None,
    };
    let mut start = base.to_vec();
    start.extend_from_slice(matcher.prefix().as_bytes());
    let mut found = std::collections::BTreeSet::new();
    let mut pace = Pace::default();
    let io = |err: tantivy::TantivyError| shard_error(ctx, err.to_string());
    for reader in ctx.searcher.segment_readers() {
        let index = reader.inverted_index(field).map_err(io)?;
        let stream = index.terms().range().ge(&start).into_stream();
        let mut stream = stream.map_err(|err| io(err.into()))?;
        while !pace.late() && stream.advance() && stream.key().starts_with(&start) {
            let word = std::str::from_utf8(&stream.key()[base.len()..]).unwrap_or_default();
            if matcher.matches(word) && !found.contains(word) {
                found.insert(word.to_owned());
            }
            if best.is_some_and(|best| found.len() > best) {
                found.pop_last();
            }
            if found.len() > max_clauses() {
                let why = format!(
                    "[{} ] exceeds maxClauseCount [ Boolean maxClauseCount is set to {}]",
                    shown::words(ctx.mappings, like),
                    max_clauses()
                );
                return Err(IndexError::of(ErrorKind::RuntimeException, why));
            }
        }
    }
    Ok(found.into_iter().collect())
}

fn unlike(class: &str) -> String {
    format!(
        "unsupported inner query, should be org.apache.lucene.search.MultiTermQuery but was {class}"
    )
}

/// Whether the field at `path` is text that keeps the positions of its words.
#[must_use]
pub fn has_places(mappings: &Mappings, path: &str) -> bool {
    let field = fields::lookup(mappings, path);
    matches!(field, Some(FieldType::Text(text)) if !text.match_only)
        && mappings.is_indexed(path)
        && mappings.has_positions(path)
}
