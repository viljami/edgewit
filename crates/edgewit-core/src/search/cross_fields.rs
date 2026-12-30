//! `multi_match` of type `cross_fields`: fields with the same analyzer are searched as one, so that each word may be in
//! any of them and `operator` and `minimum_should_match` count words, not fields.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/multi-match/#cross-fields>

use std::{borrow::Cow, convert::Infallible};

use serde_json::Value;
use tantivy::{Searcher, query::EmptyQuery};

use super::{
    bm25::Stats,
    compile::{Compiled, Context, access::searched, text},
    derived,
    dis_max::DisMax,
    full_text::{Match, Operator},
    multi_match::{self, MultiMatch},
    places::{Place, Places},
    query::{Bool, Query},
    stacked::{self, Clauses, Leaves, Stacked},
    statistics::Key,
    text::{held_by, stats_of, term_among, text_term},
};
use crate::{
    analysis::Analyzer,
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings},
    similarity::Held,
};

/// One word, or any of its synonyms, in several `text` fields, weighed as if they were one: Lucene's
/// `BlendedTermQuery`.
#[derive(Debug, Clone, PartialEq)]
pub struct Blended {
    pub words: Vec<String>,
    /// The fields and their boosts.
    pub fields: Vec<(String, f32)>,
    /// How much the fields that do not score best add to the score.
    pub tie_breaker: f32,
    /// A field that is not indexed matches nothing instead of failing.
    pub lenient: bool,
}

impl Blended {
    /// Each word in each field, with the field's boost.
    pub fn each(&self) -> impl Iterator<Item = (&str, &str, f32)> {
        self.fields.iter().flat_map(|(field, boost)| {
            let words = self.words.iter();
            words.map(|word| (field.as_str(), word.as_str(), *boost))
        })
    }
}

/// Fields whose analyzers have the same name; those that are neither `text` nor normalized have none. As in OpenSearch, a field with no analyzer in its
/// mapping is not grouped with one that names the default.
struct Group<'m> {
    analyzer: Option<(Analyzer, Cow<'m, str>)>,
    fields: Vec<(String, f32)>,
}

impl Group<'_> {
    fn name(&self) -> Option<&str> {
        self.analyzer.as_ref().map(|(_, name)| name.as_ref())
    }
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
    let named: Option<(Analyzer, Cow<'m, str>)> =
        analyzer.and_then(|name| Some((mappings.analyzers.analyzer(name)?, name.into())));
    let mut groups: Vec<Group<'m>> = Vec::new();
    for (field, weight) in fields.iter().cloned() {
        let analyzer = match fields::lookup(mappings, &field) {
            // Each is on its own: its words are in no index.
            None if derived::is_one(mappings, &field) => {
                groups.push(Group {
                    analyzer: None,
                    fields: vec![(field, weight)],
                });
                continue;
            }
            None | Some(FieldType::Object(_)) => continue,
            Some(_) if named.is_some() => named.clone(),
            Some(FieldType::Text(text)) => {
                Some((text.search_analyzer(), text.search_name().into()))
            }
            Some(_) => {
                let analyzer = mappings.keyword_analyzer(&field);
                analyzer.map(|analyzer| (analyzer.clone(), analyzer.name().to_owned().into()))
            }
        };
        let field = (field, weight);
        let name = analyzer.as_ref().map(|(_, name)| name.as_ref());
        let is_alike = |group: &&mut Group<'_>| {
            let derived = group.fields.first();
            let is_derived = derived.is_some_and(|(path, _)| derived::is_one(mappings, path));
            group.name() == name && !is_derived
        };
        match groups.iter_mut().find(is_alike) {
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
    if let Some((analyzer, _)) = &group.analyzer
        && let Some(words) = Stacked::of(analyzer, &whole)
    {
        return words_at_places(mappings, query, group, &words);
    }
    let words: Vec<String> = match &group.analyzer {
        Some((analyzer, _)) => {
            let tokens = analyzer.analyze(&whole).into_iter();
            tokens.map(|token| token.text).collect()
        }
        None => vec![whole],
    };
    let mut clauses: Vec<Query> = words
        .into_iter()
        .map(|word| any_field(mappings, query, group, vec![word]))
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

/// As [`words`], for words of which some share a place.
fn words_at_places(
    mappings: &Mappings,
    query: &MultiMatch,
    group: &Group<'_>,
    words: &Stacked,
) -> Query {
    let leaves = AnyField {
        mappings,
        query,
        group,
    };
    let how = Clauses {
        operator: query.operator,
        last_is_start: false,
        long_synonyms: query.long_synonyms,
    };
    let minimum = query.minimum_should_match.as_deref();
    stacked::whole(words.clauses(&leaves, how), 1.0, minimum)
}

/// Words searched in the fields of a group as if they were one.
struct AnyField<'a> {
    mappings: &'a Mappings,
    query: &'a MultiMatch,
    group: &'a Group<'a>,
}

impl AnyField<'_> {
    /// The best of the phrase in each field.
    fn places(&self, places: &[Place], slop: u32, max_expansions: Option<usize>) -> Query {
        let fields = self.group.fields.iter();
        let phrases = fields.map(|(field, weight)| {
            Query::Places(Places {
                field: field.clone(),
                places: places.to_vec(),
                slop,
                max_expansions,
                boost: self.query.boost * weight,
            })
        });
        Query::DisMax {
            queries: phrases.collect(),
            tie_breaker: self.query.tie_breaker.unwrap_or(0.0),
            boost: 1.0,
        }
    }
}

impl Leaves for AnyField<'_> {
    fn word(&self, word: String) -> Query {
        any_field(self.mappings, self.query, self.group, vec![word])
    }

    fn any(&self, words: Vec<String>) -> Query {
        any_field(self.mappings, self.query, self.group, words)
    }

    fn start(&self, start: String) -> Query {
        self.word(start)
    }

    fn phrase(&self, places: Vec<Place>, slop: u32) -> Query {
        self.places(&places, slop, None)
    }

    fn phrase_start(&self, places: Vec<Place>, slop: u32) -> Query {
        self.places(&places, slop, Some(self.query.max_expansions))
    }
}

/// Any of `words` in any field of `group`. Fields that are not `text` have no statistics to blend.
fn any_field(
    mappings: &Mappings,
    query: &MultiMatch,
    group: &Group<'_>,
    words: Vec<String>,
) -> Query {
    let lenient = multi_match::lenient(query);
    let (blended, others): (Vec<_>, Vec<_>) = group
        .fields
        .iter()
        .map(|(field, weight)| (field.clone(), query.boost * weight))
        .partition(|(field, _)| {
            matches!(fields::lookup(mappings, field), Some(FieldType::Text(text)) if !text.match_only)
        });
    let mut queries: Vec<Query> = others
        .iter()
        .flat_map(|field| words.iter().map(move |word| (field, word)))
        .map(|((field, boost), word)| {
            let is_keyword = fields::lookup(mappings, field) == Some(&FieldType::Keyword)
                || fields::is_match_only(mappings, field);
            Query::Match(Match {
                lenient,
                // The word is one already, also where the field splits a text.
                analyzer: is_keyword.then(|| "keyword".to_owned()),
                boost: *boost,
                ..Match::new(field, Value::String(word.clone()))
            })
        })
        .collect();
    if !blended.is_empty() {
        queries.push(Query::Blended(Blended {
            words,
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

/// A word and a field that holds it.
struct Found<'q> {
    field: &'q str,
    word: &'q str,
    boost: f32,
    held: Held,
    stats: Stats,
}

/// `query` on a shard.
///
/// # Errors
///
/// `query_shard_exception` for a field that is not indexed, unless `query` is lenient.
pub fn compile(ctx: &Context<'_>, query: &Blended) -> Result<Compiled, IndexError> {
    let mut found = Vec::new();
    for (field, word, boost) in query.each() {
        if let Err(refused) = searched(ctx, field) {
            if query.lenient {
                continue;
            }
            return Err(refused);
        }
        // Looked up for a word this shard lacks too: other nodes add these counts to theirs.
        let stats = stats_of(ctx, field);
        let held = held_by(ctx, field, &stats.weighing, &text_term(ctx, field, word));
        if held.documents > 0 {
            found.push(Found {
                field,
                word,
                boost,
                held,
                stats,
            });
        }
    }
    let read = |searcher: &Searcher| {
        let segments = searcher.segment_readers().iter();
        let documents = segments.map(|reader| u64::from(reader.max_doc())).sum();
        Ok::<_, Infallible>([documents, 0, 0])
    };
    let Ok([documents, ..]) = ctx.counted(|| Key::Documents, read);
    if found.len() > 1 {
        let words = found.iter().map(|found| found.stats.sum_total_term_freq);
        let least = words.min().unwrap_or(0);
        let own: Vec<u64> = found.iter().map(|found| found.held.documents).collect();
        let mut occurrences = 0;
        for (found, blended) in found.iter_mut().zip(blend(&own, least.min(documents))) {
            found.held.documents = blended.min(found.stats.doc_count);
            occurrences += found.held.occurrences.max(found.held.documents);
        }
        for found in &mut found {
            found.held.occurrences = occurrences.min(least);
        }
    }
    let mut queries: Vec<Compiled> = found
        .iter()
        .map(|found| {
            let weighed = (found.held, found.stats.clone());
            term_among(ctx, found.field, found.word, weighed, found.boost)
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
