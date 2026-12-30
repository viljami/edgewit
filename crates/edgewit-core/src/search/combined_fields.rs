//! `combined_fields`: `text` fields searched as if their texts were one, so that a word counts the same in any of them and
//! is as rare as it is in all of them together (BM25F, ADR 0248).
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/combined-fields/>

use super::{
    compile::{self, Compiled, Context},
    derived,
    describe::{describe, java_float},
    full_text::{LongSynonyms, Operator},
    minimum,
    multi_match::expand,
    places::Place,
    query::{Bool, Query},
    stacked::{self, Clauses, Leaves, Stacked},
    uncreated,
};
use crate::{
    analysis::Analyzer,
    error::IndexError,
    fields, java_hash,
    mapping::{FieldType, Mappings, derived::DERIVED},
};

mod parse;
mod word;

pub use parse::parse;
pub use word::{Word, compile as compile_word};

/// A `combined_fields` query.
#[derive(Debug, Clone, PartialEq)]
pub struct CombinedFields {
    pub query: String,
    /// Field names or patterns, and how much a word in each counts.
    pub fields: Vec<(String, f32)>,
    pub operator: Operator,
    pub minimum_should_match: Option<String>,
    pub boost: f32,
}

/// `query` on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field that is not `text`, for fields whose texts are not split alike, and
/// for a weight below 1; its `illegal_argument_exception` when only some of the fields have `norms`.
pub fn compile(ctx: &Context<'_>, query: &CombinedFields) -> Result<Compiled, IndexError> {
    let query = rewrite(ctx.mappings, query);
    let query = query.map_err(|why| uncreated::by(ctx, why))?;
    compile::compile(&query, ctx)
}

/// The query that `query` stands for: a clause for each word.
///
/// # Errors
///
/// Why the fields cannot be searched together.
pub fn rewrite(mappings: &Mappings, query: &CombinedFields) -> Result<Query, IndexError> {
    let mut fields = mapped(mappings, &query.fields);
    let Some(analyzer) = analyzer(mappings, &fields)? else {
        return Ok(Query::MatchNone);
    };
    // A field and its alias are one; the larger weight counts.
    fields.sort_by(|(a, x), (b, y)| a.cmp(b).then(y.total_cmp(x)));
    fields.dedup_by(|(a, _), (b, _)| a == b);
    let words = Words {
        fields: &fields,
        operator: query.operator,
    };
    let whole = if let Some(stacked) = Stacked::of(&analyzer, &query.query) {
        let how = Clauses {
            operator: query.operator,
            last_is_start: false,
            long_synonyms: LongSynonyms::Words,
        };
        stacked.clauses(&words, how)
    } else {
        let tokens = analyzer.analyze(&query.query).into_iter();
        let mut clauses: Vec<Query> = tokens.map(|token| words.word(token.text)).collect();
        match clauses.len() {
            0 => return Ok(Query::MatchNone),
            1 => clauses.remove(0),
            _ => words.together(clauses),
        }
    };
    if fields.iter().any(|(_, weight)| *weight < 1.0) {
        return Err(IndexError::illegal_argument(
            "weight must be greater or equal to 1",
        ));
    }
    let minimum = query.minimum_should_match.as_deref();
    if let (Some(minimum), Query::Bool(bool)) = (minimum, &whole) {
        minimum::parse(minimum, bool.should.len())?;
    }
    Ok(stacked::whole(whole, query.boost, minimum))
}

/// Whether `query` is for one word alone, which Lucene takes for the whole query.
#[must_use]
pub fn is_one_word(mappings: &Mappings, query: &CombinedFields) -> bool {
    let Ok(Query::Bool(bool)) = rewrite(mappings, query) else {
        return false;
    };
    matches!(
        bool.must.iter().chain(&bool.should).collect::<Vec<_>>()[..],
        [Query::CombinedWord(_)]
    )
}

/// The fields that `patterns` stand for on an index, with their weights.
fn mapped(mappings: &Mappings, patterns: &[(String, f32)]) -> Vec<(String, f32)> {
    if patterns.is_empty() {
        return Vec::new();
    }
    let mut fields = expand(mappings, patterns);
    fields.retain(|(field, _)| {
        let found = fields::lookup(mappings, field);
        derived::is_one(mappings, field)
            || fields::is_metadata(field)
            || !matches!(found, None | Some(FieldType::Object(_)))
    });
    fields
}

/// The analyzer that `fields` share; `None` without any.
fn analyzer(mappings: &Mappings, fields: &[(String, f32)]) -> Result<Option<Analyzer>, IndexError> {
    let mut texts = Vec::with_capacity(fields.len());
    for (field, _) in fields {
        let found = fields::lookup(mappings, field);
        let kind = match found {
            Some(found) if !fields::is_metadata(field) => mappings.type_name(field, found),
            None if derived::is_one(mappings, field) => DERIVED,
            _ => field.as_str(),
        };
        match found {
            Some(FieldType::Text(text)) if kind == "text" => texts.push(text),
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "Field [{field}] of type [{kind}] does not support [combined_fields] queries"
                )));
            }
        }
    }
    let Some((first, others)) = texts.split_first() else {
        return Ok(None);
    };
    if others
        .iter()
        .any(|other| other.search_name() != first.search_name())
    {
        let why = "All fields in [combined_fields] query must have the same search analyzer";
        return Err(IndexError::illegal_argument(why));
    }
    Ok(Some(first.search_analyzer()))
}

/// Makes the clauses, each a `bool` as in OpenSearch.
struct Words<'a> {
    fields: &'a [(String, f32)],
    operator: Operator,
}

impl Words<'_> {
    fn together(&self, clauses: Vec<Query>) -> Query {
        let (must, should) = match self.operator {
            Operator::And => (clauses, Vec::new()),
            Operator::Or => (Vec::new(), clauses),
        };
        Query::Bool(Bool {
            must,
            should,
            boost: 1.0,
            ..Bool::default()
        })
    }
}

impl Leaves for Words<'_> {
    fn word(&self, word: String) -> Query {
        self.any(vec![word])
    }

    /// Each scores by itself, and with `and` every one must be there.
    fn any(&self, words: Vec<String>) -> Query {
        let words = words.into_iter().map(|word| {
            Query::CombinedWord(Word {
                word,
                fields: self.fields.to_vec(),
            })
        });
        self.together(words.collect())
    }

    fn start(&self, start: String) -> Query {
        self.word(start)
    }

    // `LongSynonyms::Words` asks for no phrases.
    fn phrase(&self, _: Vec<Place>, _: u32) -> Query {
        Query::MatchNone
    }

    fn phrase_start(&self, _: Vec<Place>, _: u32) -> Query {
        Query::MatchNone
    }
}

/// `query` on an index with `mappings`, as Lucene shows it.
#[must_use]
pub fn shown(mappings: &Mappings, query: &CombinedFields) -> String {
    let why = if mapped(mappings, &query.fields).is_empty() {
        let mut names = query.fields.clone();
        java_hash::in_map_order(&mut names, |(name, _)| name);
        let names: Vec<String> = names.into_iter().map(|(name, _)| name).collect();
        format!("unmapped fields [{}]", names.join(", "))
    } else {
        match rewrite(mappings, query) {
            Ok(Query::MatchNone) => "Matching no documents because no terms present".to_owned(),
            Ok(query) => return describe(&query, mappings),
            Err(why) => why.reason,
        }
    };
    format!("MatchNoDocsQuery(\"{why}\")")
}

/// `word` as Lucene shows it.
#[must_use]
pub fn shown_word(word: &Word) -> String {
    let fields = word.fields.iter().map(|(field, weight)| {
        if weight.to_bits() == 1.0_f32.to_bits() {
            field.clone()
        } else {
            format!("{field}^{}", java_float(*weight))
        }
    });
    let fields: Vec<String> = fields.collect();
    format!("CombinedFieldQuery(({})({}))", fields.join(" "), word.word)
}

#[cfg(test)]
mod tests;
