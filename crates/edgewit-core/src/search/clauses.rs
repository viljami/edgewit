//! The clauses of a whole query against `indices.query.bool.max_clause_count`, counted as Lucene counts them
//! (ADR 0114): nested `bool`s that say the same as one `bool` first become it, and that `bool` may hold no more than the
//! limit; then the terms, phrases and ranges of all of them may be no more than one past it. A number, date, address
//! or point counts twice, for its index and its doc values.
//!
//! Lucene drops clauses this shard's values make pointless, such as a range that holds all of them, before it counts.
//! Edgewit counts them.

use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
};

use super::{
    aliased,
    boolean::minimum_should_match,
    by_word::{self, by_word},
    compile::{self, Compiled, Context, text},
    full_text::{Match, Operator},
    fuzzy::{self, Fuzzy},
    limits,
    multi_match::{self, MultiMatch},
    query::{Bool, Query},
    query_string,
    text::tokens,
};
use crate::{
    error::IndexError,
    fields,
    mapping::{FieldType, Seeks},
};

/// The tantivy query for the whole query of a search on this shard.
///
/// # Errors
///
/// Those of [`compile::compile`], then Lucene's `too_many_clauses` for one `bool` or `too_many_nested_clauses` for the
/// whole query past the limit.
pub fn compile(query: &Query, ctx: &Context<'_>) -> Result<Compiled, IndexError> {
    let query = &*aliased::on(ctx, query);
    let compiled = compile::compile(query, ctx)?;
    check(ctx, query)?;
    Ok(compiled)
}

/// Refuses `query`, which compiles on this shard, when it holds more clauses than the node allows.
fn check(ctx: &Context<'_>, query: &Query) -> Result<(), IndexError> {
    let counted = |merge| {
        let counter = Counter {
            ctx,
            merge,
            query_string: false,
        };
        let clauses = counter.shape(query, true)?.leaves();
        limits::check_tree(clauses)
    };
    // Lucene merges equal clauses. Telling them apart takes longer than counting, and few queries come near the limit.
    counted(false).or_else(|_| counted(true))
}

/// A clause: what tells it from others, and the leaves Lucene counts in it.
struct Clause {
    key: u64,
    /// None for one that matches nothing, such as a term of a field the index does not have.
    leaves: usize,
}

/// What a `bool` that only excludes documents starts from.
const EVERY_DOCUMENT: Clause = Clause { key: 1, leaves: 1 };

/// Leaves one of each group of equal clauses.
fn merge(clauses: &mut Vec<Clause>) {
    let mut seen = HashSet::new();
    clauses.retain(|clause| seen.insert(clause.key));
}

/// How a query is built, which decides whether a `bool` around it takes its clauses in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// Any one of its clauses matches.
    Any,
    /// Every one of its clauses matches.
    All,
    Whole,
}

struct Shape {
    form: Form,
    /// Whether its score is not the sum of its clauses' scores, so that only a `filter` can take them in.
    boosted: bool,
    clauses: Vec<Clause>,
    /// The clauses that exclude documents.
    not: Vec<Clause>,
}

impl Shape {
    fn whole(clauses: Vec<Clause>) -> Self {
        Self {
            form: Form::Whole,
            boosted: false,
            clauses,
            not: Vec::new(),
        }
    }

    fn leaves(&self) -> usize {
        let clauses = self.clauses.iter().chain(&self.not);
        clauses.map(|clause| clause.leaves).sum()
    }
}

struct Counter<'a> {
    ctx: &'a Context<'a>,
    /// Whether equal clauses count once.
    merge: bool,
    /// Whether the query is one that a `query_string` stands for.
    query_string: bool,
}

impl Counter<'_> {
    /// The clauses of `query`, which `scores` when they are not only a filter.
    fn shape(&self, query: &Query, scores: bool) -> Result<Shape, IndexError> {
        Ok(match query {
            Query::Bool(query) => self.boolean(query, scores)?,
            Query::Match(query) => match by_word(self.ctx.mappings, query) {
                Some(words) => self.shape(&words, scores)?,
                None => self.words(query),
            },
            Query::MatchPhrase(phrase) => match by_word::phrase(self.ctx.mappings, phrase) {
                Some(words) => self.shape(&words, scores)?,
                None => self.alone(query),
            },
            Query::PhrasePrefix(phrase) => {
                match by_word::phrase_prefix(self.ctx.mappings, phrase) {
                    Some(words) => self.shape(&words, scores)?,
                    None => self.alone(query),
                }
            }
            Query::MultiMatch(query) => match multi_match::as_bool(self.ctx, query) {
                Some(summed) => self.boolean(&summed, scores)?,
                None => self.any(&self.fields(query), scores)?,
            },
            Query::QueryString(query) => Counter {
                query_string: query.simple.is_none(),
                ..*self
            }
            .shape(&query_string::expand(self.ctx, query)?, scores)?,
            Query::ConstantScore { filter, .. } => Shape {
                boosted: true,
                ..self.shape(filter, false)?
            },
            Query::DisMax { queries, boost, .. } => Shape {
                boosted: boost.to_bits() != 1.0_f32.to_bits(),
                ..self.any(queries, scores)?
            },
            Query::AllFields(query) => Counter {
                ctx: &self.ctx.all_fields(),
                ..*self
            }
            .shape(query, scores)?,
            Query::Outside(query) => self.shape(query, scores)?,
            Query::MatchNone => Shape::whole(Vec::new()),
            Query::Boosting(query) => Shape {
                form: Form::Whole,
                ..self.shape(&query.positive, scores)?
            },
            Query::FunctionScore(query) => Shape {
                form: Form::Whole,
                ..self.shape(&query.query, scores)?
            },
            Query::Fuzzy(query) => self.near(query)?,
            Query::Nested(query) => Shape {
                form: Form::Whole,
                boosted: true,
                ..self.shape(&query.query, scores)?
            },
            Query::MatchAll { .. } => Shape::whole(vec![EVERY_DOCUMENT]),
            leaf => self.alone(leaf),
        })
    }

    /// The shape of a query that holds no other.
    fn alone(&self, leaf: &Query) -> Shape {
        Shape::whole(vec![Clause {
            key: self.key(leaf),
            leaves: self.leaf(leaf),
        }])
    }

    /// The query of each field of `query`. OpenSearch gives a field that is not `text` all the words of a `query_string`
    /// up to its next operator as one value. Edgewit gives it one word at a time, so there these words do not count.
    fn fields(&self, query: &MultiMatch) -> Vec<Query> {
        let mut queries = multi_match::queries(self.ctx.mappings, query);
        let is_text = |query: &Query| match query {
            Query::Match(query) => matches!(
                fields::lookup(self.ctx.mappings, &query.field),
                Some(FieldType::Text(_))
            ),
            _ => false,
        };
        if self.query_string && queries.iter().any(is_text) {
            queries.retain(is_text);
        }
        queries
    }

    /// The best of `queries`, or the one there is.
    fn any(&self, queries: &[Query], scores: bool) -> Result<Shape, IndexError> {
        if let [one] = queries {
            return self.shape(one, scores);
        }
        let clauses = queries.iter().map(|query| {
            Ok(Clause {
                key: self.key(query),
                leaves: self.shape(query, scores)?.leaves(),
            })
        });
        Ok(Shape::whole(clauses.collect::<Result<_, IndexError>>()?))
    }

    /// The clauses of `queries` in a `bool`, those of the ones `inlined` accepts in their place and what those
    /// exclude in `not`.
    fn list(
        &self,
        queries: &[&Query],
        scores: bool,
        not: &mut Vec<Clause>,
        inlined: impl Fn(&Shape) -> bool,
    ) -> Result<Vec<Clause>, IndexError> {
        let mut clauses = Vec::with_capacity(queries.len());
        for query in queries {
            let shape = self.shape(query, scores)?;
            if inlined(&shape) {
                not.extend(shape.not);
                clauses.extend(shape.clauses);
            } else {
                clauses.push(Clause {
                    key: self.key(query),
                    leaves: shape.leaves(),
                });
            }
        }
        Ok(clauses)
    }

    fn boolean(&self, query: &Bool, scores: bool) -> Result<Shape, IndexError> {
        let boosted = query.boost.to_bits() != 1.0_f32.to_bits();
        let minimum = query
            .minimum_should_match
            .as_deref()
            .map_or(0, |spec| minimum_should_match(spec, query.should.len()));
        if minimum > query.should.len() {
            return Ok(Shape::whole(Vec::new()));
        }
        let mut required: Vec<&Query> = query.must.iter().collect();
        let mut optional: Vec<&Query> = query.should.iter().collect();
        if minimum == optional.len() {
            required.append(&mut optional);
        }
        let filter: Vec<&Query> = query.filter.iter().collect();
        match (
            required.as_slice(),
            optional.is_empty() && query.must_not.is_empty(),
            filter.as_slice(),
        ) {
            ([one], true, []) if !boosted => return self.shape(one, scores),
            ([], true, [one]) => {
                return Ok(Shape {
                    boosted: true,
                    ..self.shape(one, false)?
                });
            }
            _ => {}
        }
        let chosen = !required.is_empty() || !filter.is_empty();
        if chosen && minimum == 0 && !scores {
            // Clauses that only add to a score do nothing where there is none.
            optional.clear();
        }
        let any = minimum <= 1;
        let mut not = Vec::new();
        let mut must = self.list(&required, scores, &mut not, |shape| {
            shape.form == Form::All && !(shape.boosted && scores)
        })?;
        let mut should = self.list(&optional, scores, &mut not, |shape| {
            shape.form == Form::Any && !(shape.boosted && scores) && any
        })?;
        let mut filter = self.list(&filter, false, &mut not, |shape| shape.form == Form::All)?;
        if [&must, &filter]
            .into_iter()
            .flatten()
            .any(|clause| clause.leaves == 0)
        {
            return Ok(Shape::whole(Vec::new()));
        }
        should.retain(|clause| clause.leaves > 0);
        let must_not: Vec<&Query> = query.must_not.iter().collect();
        let excluded = self.list(&must_not, false, &mut Vec::new(), |_| false)?;
        not.extend(excluded);
        if !chosen && optional.is_empty() {
            filter.push(EVERY_DOCUMENT);
        }
        if must.len() + filter.len() > 1 {
            filter.retain(|clause| clause.key != EVERY_DOCUMENT.key);
        }
        if self.merge {
            merge(&mut must);
            merge(&mut filter);
            merge(&mut not);
            if any {
                merge(&mut should);
            }
        }
        limits::check_bool(must.len() + should.len() + filter.len() + not.len())?;
        let form = if optional.is_empty() {
            Form::All
        } else if must.is_empty() && filter.is_empty() && not.is_empty() && any {
            Form::Any
        } else {
            Form::Whole
        };
        Ok(Shape {
            form,
            boosted,
            clauses: [must, should, filter].into_iter().flatten().collect(),
            not,
        })
    }

    /// A `match`: a clause for each of its words.
    fn words(&self, query: &Match) -> Shape {
        let field = query.field.as_str();
        let words = self.tokens(
            field,
            query.analyzer.as_deref(),
            &text(&query.query),
            Seeks::Words,
        );
        let Some(mut words) = words else {
            return Shape::whole(vec![Clause {
                key: self.key(&Query::Match(query.clone())),
                // With `lenient`, a value the field cannot hold matches nothing.
                leaves: compile::term(self.ctx, field, &query.query, 1.0)
                    .map_or(0, |_| self.values(field)),
            }]);
        };
        let minimum = query
            .minimum_should_match
            .as_deref()
            .map_or(0, |spec| minimum_should_match(spec, words.len()));
        if minimum <= 1 {
            let mut seen = HashSet::new();
            words.retain(|word| seen.insert(word.clone()));
        }
        Shape {
            form: match query.operator {
                Operator::And => Form::All,
                Operator::Or if minimum <= 1 => Form::Any,
                Operator::Or => Form::Whole,
            },
            boosted: query.boost.to_bits() != 1.0_f32.to_bits(),
            clauses: words
                .iter()
                .map(|word| Clause {
                    key: hash(&(field, word)),
                    leaves: 1,
                })
                .collect(),
            not: Vec::new(),
        }
    }

    /// A fuzzy word: a clause for each term it finds, which a `bool` takes in as it does those of a `match`. Lucene does
    /// not merge the same term found by two words: each has its own boost.
    fn near(&self, query: &Fuzzy) -> Result<Shape, IndexError> {
        let terms = fuzzy::clauses(self.ctx, query, self.merge)?;
        Ok(Shape {
            form: match query.fields.as_slice() {
                [_] => Form::Any,
                _ => Form::Whole,
            },
            boosted: query.boost.to_bits() != 1.0_f32.to_bits(),
            clauses: terms
                .iter()
                .map(|(field, word)| Clause {
                    key: hash(&(field, word, &query.value)),
                    leaves: 1,
                })
                .collect(),
            not: Vec::new(),
        })
    }

    /// The words of `text` in the `text` field `field`, or `None` when it is another field.
    fn tokens(
        &self,
        field: &str,
        analyzer: Option<&str>,
        text: &str,
        seeks: Seeks,
    ) -> Option<Vec<String>> {
        let mapped = fields::lookup(self.ctx.mappings, field);
        matches!(mapped, Some(FieldType::Text(_))).then(|| {
            tokens(self.ctx, field, analyzer, text, seeks)
                .unwrap_or_default()
                .into_iter()
                .map(|(word, _)| word)
                .collect()
        })
    }

    /// The leaves of a query that holds no other.
    fn leaf(&self, query: &Query) -> usize {
        match query {
            Query::Terms { values, .. } if values.is_empty() => 0,
            Query::Term { field, .. } | Query::Terms { field, .. } | Query::Geo { field, .. } => {
                self.values(field)
            }
            Query::TermsSet(query) => query.values.len() * self.values(&query.field),
            Query::Range(range) => self.values(&range.field),
            Query::Shape(query) => self.values(&query.field),
            Query::Exists { field, .. } => self.values(field).min(1),
            Query::TermPattern(query) => self.values(&query.field).min(1),
            Query::PhrasePrefix(query) => {
                let words = self.tokens(
                    &query.field,
                    query.analyzer.as_deref(),
                    &query.query,
                    Seeks::Phrase,
                );
                words.map_or(0, |words| words.len())
            }
            // Lucene counts each place of a phrase that may have several words at one.
            Query::Places(query)
                if query.max_expansions.is_some()
                    || query.places.iter().any(|place| place.words.len() > 1) =>
            {
                query.places.len()
            }
            Query::Spans(query) => query.span.leaves(),
            Query::ParentId(_) => 2,
            Query::Blended(query) => query.words.len() * query.fields.len(),
            Query::MatchPhrase(query) => {
                let words = self.tokens(
                    &query.field,
                    query.analyzer.as_deref(),
                    &text(&query.query),
                    Seeks::Phrase,
                );
                words.map_or_else(|| self.values(&query.field), |words| words.len().min(1))
            }
            _ => 1,
        }
    }

    /// The leaves of a query for values of `field`: none without the field.
    fn values(&self, field: &str) -> usize {
        match fields::lookup(self.ctx.mappings, field) {
            None | Some(FieldType::Object(_)) => 0,
            Some(FieldType::Keyword | FieldType::Text(_) | FieldType::Boolean) => 1,
            Some(_) => 2,
        }
    }

    /// What `query` matches and how, as a number equal clauses share. Their boosts do not matter: Lucene adds them up.
    fn key(&self, query: &Query) -> u64 {
        if !self.merge {
            return 0;
        }
        let mut query = query.clone();
        match &mut query {
            Query::Term { boost, .. }
            | Query::Terms { boost, .. }
            | Query::Exists { boost, .. }
            | Query::Ids { boost, .. }
            | Query::Geo { boost, .. }
            | Query::ConstantScore { boost, .. } => *boost = 1.0,
            Query::Range(range) => range.boost = 1.0,
            Query::Shape(query) => query.boost = 1.0,
            Query::RankFeature(query) => query.boost = 1.0,
            Query::Related(query) => query.boost = 1.0,
            Query::ParentId(query) => query.boost = 1.0,
            Query::Bool(query) => query.boost = 1.0,
            Query::MatchPhrase(query) => query.boost = 1.0,
            Query::TermPattern(query) => query.boost = 1.0,
            _ => {}
        }
        hash(&format!("{query:?}"))
    }
}

fn hash(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests;
