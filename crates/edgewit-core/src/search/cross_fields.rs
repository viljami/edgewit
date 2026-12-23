//! `multi_match` of type `cross_fields`: fields with the same analyzer are searched as one, so that each word may be in
//! any of them and `operator` and `minimum_should_match` count words, not fields.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/multi-match/#cross-fields>

use serde_json::Value;
use tantivy::query::EmptyQuery;

use super::{
    bm25::Stats,
    compile::{Compiled, Context, access::searched, text},
    dis_max::DisMax,
    full_text::{Match, Operator},
    multi_match::{self, MultiMatch},
    query::{Bool, Query},
    text::{stats_of, term_among, term_doc_freq},
};
use crate::{
    analysis::Analyzer,
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings},
};

/// One word in several `text` fields, weighed as if they were one: Lucene's `BlendedTermQuery`.
#[derive(Debug, Clone, PartialEq)]
pub struct Blended {
    pub word: String,
    /// The fields and their boosts.
    pub fields: Vec<(String, f32)>,
    /// How much the fields that do not score best add to the score.
    pub tie_breaker: f32,
    /// A field that is not indexed matches nothing instead of failing.
    pub lenient: bool,
}

/// Fields with the same analyzer; those that are not `text` have none. As in OpenSearch, a field with no analyzer in its
/// mapping is not grouped with one that names the default.
struct Group<'m> {
    analyzer: Option<(Analyzer, &'m str)>,
    fields: Vec<(String, f32)>,
}

/// The query that `query` stands for: the best of its groups of fields.
#[must_use]
pub fn rewrite(mappings: &Mappings, query: &MultiMatch) -> Query {
    let fields = multi_match::expand(mappings, &query.fields);
    let mut queries: Vec<Query> = groups(mappings, &fields, query.analyzer.as_deref())
        .iter()
        .map(|group| match group.fields.as_slice() {
            [(field, weight)] => Query::Match(multi_match::field_match(query, field, *weight)),
            _ => words(mappings, query, group),
        })
        .collect();
    if queries.len() == 1 {
        return queries.remove(0);
    }
    Query::DisMax {
        queries,
        tie_breaker: query.tie_breaker.unwrap_or(0.0),
        boost: 1.0,
    }
}

/// Whether each word searched in `fields` is one clause: they are analyzed alike.
#[must_use]
pub fn by_word(mappings: &Mappings, fields: &[(String, f32)], analyzer: Option<&str>) -> bool {
    matches!(
        groups(mappings, fields, analyzer).as_slice(),
        [Group {
            analyzer: Some(_),
            ..
        }]
    )
}

fn groups<'m>(
    mappings: &'m Mappings,
    fields: &[(String, f32)],
    analyzer: Option<&'m str>,
) -> Vec<Group<'m>> {
    let named = analyzer.and_then(|name| Some((Analyzer::named(name)?, name)));
    let mut groups: Vec<Group<'m>> = Vec::new();
    for (field, weight) in fields.iter().cloned() {
        let analyzer = match fields::lookup(mappings, &field) {
            None | Some(FieldType::Object(_)) => continue,
            Some(_) if named.is_some() => named,
            Some(FieldType::Text(text)) => Some((
                text.search_analyzer(),
                text.named_search_analyzer().unwrap_or("default"),
            )),
            Some(_) => None,
        };
        let field = (field, weight);
        match groups.iter_mut().find(|group| group.analyzer == analyzer) {
            Some(group) => group.fields.push(field),
            None => groups.push(Group {
                analyzer,
                fields: vec![field],
            }),
        }
    }
    groups
}

/// The words of `query` in the fields of `group`, one clause for each.
fn words(mappings: &Mappings, query: &MultiMatch, group: &Group<'_>) -> Query {
    let whole = text(&query.query);
    let words: Vec<String> = match group.analyzer {
        Some((analyzer, _)) => {
            let tokens = analyzer.analyze(&whole).into_iter();
            tokens.map(|token| token.text).collect()
        }
        None => vec![whole],
    };
    let mut clauses: Vec<Query> = words
        .into_iter()
        .map(|word| any_field(mappings, query, group, word))
        .collect();
    match clauses.len() {
        0 if query.zero_terms_all => Query::MatchAll { boost: query.boost },
        0 => Query::Ids {
            values: Vec::new(),
            boost: 1.0,
        },
        1 => clauses.remove(0),
        _ => {
            let (must, should) = match query.operator {
                Operator::And => (clauses, Vec::new()),
                Operator::Or => (Vec::new(), clauses),
            };
            Query::Bool(Bool {
                must,
                should,
                minimum_should_match: query.minimum_should_match.clone(),
                boost: 1.0,
                ..Bool::default()
            })
        }
    }
}

/// `word` in any field of `group`. Fields that are not `text` have no statistics to blend.
fn any_field(mappings: &Mappings, query: &MultiMatch, group: &Group<'_>, word: String) -> Query {
    let lenient = multi_match::lenient(query);
    let (blended, others): (Vec<_>, Vec<_>) = group
        .fields
        .iter()
        .map(|(field, weight)| (field.clone(), query.boost * weight))
        .partition(|(field, _)| {
            matches!(fields::lookup(mappings, field), Some(FieldType::Text(_)))
        });
    let mut queries: Vec<Query> = others
        .into_iter()
        .map(|(field, boost)| {
            Query::Match(Match {
                lenient,
                boost,
                ..Match::new(&field, Value::String(word.clone()))
            })
        })
        .collect();
    if !blended.is_empty() {
        queries.push(Query::Blended(Blended {
            word,
            fields: blended,
            tie_breaker: query.tie_breaker.unwrap_or(0.0),
            lenient,
        }));
    }
    if queries.len() == 1 {
        return queries.remove(0);
    }
    Query::DisMax {
        queries,
        tie_breaker: query.tie_breaker.unwrap_or(0.0),
        boost: 1.0,
    }
}

/// A field that holds the word.
struct Found<'q> {
    field: &'q str,
    boost: f32,
    doc_freq: u64,
    stats: Stats,
}

/// `query` on a shard.
///
/// # Errors
///
/// `query_shard_exception` for a field that is not indexed, unless `query` is lenient.
pub fn compile(ctx: &Context<'_>, query: &Blended) -> Result<Compiled, IndexError> {
    let mut found = Vec::new();
    for (field, boost) in &query.fields {
        if let Err(refused) = searched(ctx, field) {
            if query.lenient {
                continue;
            }
            return Err(refused);
        }
        let doc_freq = term_doc_freq(ctx, field, &query.word);
        if doc_freq > 0 {
            found.push(Found {
                field,
                boost: *boost,
                doc_freq,
                stats: stats_of(ctx, field),
            });
        }
    }
    if found.len() > 1 {
        let documents = ctx.weighed_by().iter().map(|searcher| {
            let segments = searcher.segment_readers().iter();
            segments
                .map(|reader| u64::from(reader.max_doc()))
                .sum::<u64>()
        });
        let words = found.iter().map(|found| found.stats.sum_total_term_freq);
        let most = words.chain([documents.sum()]).min().unwrap_or(0);
        let own: Vec<u64> = found.iter().map(|found| found.doc_freq).collect();
        for (found, doc_freq) in found.iter_mut().zip(blend(&own, most)) {
            found.doc_freq = doc_freq;
        }
    }
    let mut queries: Vec<Compiled> = found
        .iter()
        .map(|found| {
            let stats = found.stats;
            let doc_freq = found.doc_freq.min(stats.doc_count);
            term_among(
                ctx,
                found.field,
                &query.word,
                (doc_freq, stats),
                found.boost,
            )
        })
        .collect();
    if queries.len() <= 1 {
        return Ok(queries.pop().unwrap_or_else(|| Box::new(EmptyQuery)));
    }
    Ok(Box::new(DisMax {
        queries,
        tie_breaker: query.tie_breaker,
        boost: 1.0,
    }))
}

/// The document frequency each field is weighed with, given its own: that of the word in the field that has it most
/// often, and one more for each higher frequency, so that a field where the word is common counts a little more. None
/// is over `most`. As Lucene's `BlendedTermQuery`.
fn blend(doc_freqs: &[u64], most: u64) -> Vec<u64> {
    let mut distinct = doc_freqs.to_vec();
    distinct.sort_unstable_by(|a, b| b.cmp(a));
    distinct.dedup();
    let highest = most.min(distinct.first().copied().unwrap_or(0));
    let blended = doc_freqs.iter().map(|doc_freq| {
        let higher = distinct.iter().take_while(|other| *other > doc_freq);
        most.min(higher.fold(highest, |sum, _| sum + 1))
    });
    blended.collect()
}

#[cfg(test)]
mod tests;
