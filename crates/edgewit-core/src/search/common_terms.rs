//! The deprecated `common` query: a document needs the rare words of a text, and the words that many documents have only add
//! to its score. Each shard tells them apart by its own documents, as Lucene's `CommonTermsQuery` does.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/common/>

mod parse;

pub use parse::parse;

use num_traits::AsPrimitive;
use tantivy::Searcher;

use super::{
    compile::Context,
    describe,
    full_text::Operator,
    minimum, more_like_this,
    query::{Bool, Query},
};
use crate::{error::IndexError, fields, mapping::FieldType, mapping::Mappings};

/// A `common` query.
#[derive(Debug, Clone, PartialEq)]
pub struct CommonTerms {
    pub field: String,
    pub text: String,
    pub analyzer: Option<String>,
    /// A word is common in more than this share of the documents, or from 1 on in more than this many.
    pub cutoff: f32,
    pub rare: Wanted,
    pub common: Wanted,
    pub boost: f32,
}

/// How many of some words a document needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub operator: Operator,
    pub minimum_should_match: Option<String>,
}

impl Wanted {
    /// The least number of `count` words that `minimum_should_match` asks for.
    fn least(&self, count: usize) -> Result<usize, IndexError> {
        match &self.minimum_should_match {
            Some(spec) if count > 0 && self.operator == Operator::Or => minimum::parse(spec, count),
            _ => Ok(0),
        }
    }
}

/// The query that `query` stands for on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for an analyzer that the index lacks, and Java's words for a
/// `minimum_should_match` that is none.
pub fn rewrite(ctx: &Context<'_>, query: &CommonTerms) -> Result<Query, IndexError> {
    if let Some(name) = &query.analyzer {
        super::text::named_analyzer(ctx, parse::NAME, "analyzer", name)?;
    }
    let mut words = words(ctx.mappings, query)?;
    let fields = [query.field.clone()];
    let shard = more_like_this::Shard::of(ctx, &fields)?;
    let found = |word: String, documents| {
        if has_words(ctx.mappings, &query.field) {
            shard.clause(word, documents)
        } else {
            Ok(Query::MatchNone)
        }
    };
    if words.len() < 2 {
        let Some(word) = words.pop() else {
            return Ok(Query::MatchNone);
        };
        let documents = shard.documents_with(&word)?;
        return Ok(together(
            vec![found(word, documents)?],
            0,
            true,
            query.boost,
        ));
    }
    let searcher = ctx.nesting.counted().unwrap_or(ctx.searcher);
    let (mut rare, mut common) = (Vec::new(), Vec::new());
    for word in words {
        let documents = shard.documents_with(&word)?;
        let clause = found(word, documents)?;
        if is_common(documents, query.cutoff, searcher) {
            common.push(clause);
        } else {
            rare.push(clause);
        }
    }
    let of_rare = query.rare.least(rare.len())?;
    let of_common = query.common.least(common.len())?;
    let needs_all = |wanted: &Wanted| wanted.operator == Operator::And;
    if rare.is_empty() {
        // Without a rare word, a document needs all of the common ones.
        let all = needs_all(&query.common) || of_common == 0;
        return Ok(together(common, of_common, all, query.boost));
    }
    let rare = together(rare, of_rare, needs_all(&query.rare), 1.0);
    if common.is_empty() {
        return Ok(together(vec![rare], 0, true, query.boost));
    }
    // Any of them adds to the score then, as it stands.
    let is_any = !needs_all(&query.common) && of_common < 2;
    let should = if is_any {
        common
    } else {
        vec![together(common, of_common, needs_all(&query.common), 1.0)]
    };
    Ok(Query::Bool(Bool {
        must: vec![rare],
        should,
        boost: query.boost,
        ..Bool::default()
    }))
}

/// The query for every document with a word of `query`: more than those that it finds.
#[must_use]
pub fn relaxed(mappings: &Mappings, query: &CommonTerms) -> Query {
    let words = words(mappings, query).unwrap_or_default().into_iter();
    let clauses = words.filter(|_| has_words(mappings, &query.field));
    let clauses = clauses.map(|word| Query::Term {
        field: query.field.clone(),
        value: word.into(),
        boost: 1.0,
    });
    together(clauses.collect(), 0, false, 1.0)
}

/// The words of the text, repeated ones too.
///
/// # Errors
///
/// OpenSearch's for a text that the analyzer cannot read.
pub fn words(mappings: &Mappings, query: &CommonTerms) -> Result<Vec<String>, IndexError> {
    more_like_this::words_of(
        mappings,
        &query.field,
        query.analyzer.as_deref(),
        &query.text,
    )
}

/// `query` as Lucene shows it.
#[must_use]
pub fn shown(mappings: &Mappings, query: &CommonTerms) -> String {
    let words = words(mappings, query).unwrap_or_default().into_iter();
    let words: Vec<String> = words
        .map(|word| format!("{}:{word}", query.field))
        .collect();
    describe::boosted(words.join(", "), query.boost)
}

/// Whether the field at `path` keeps words that a term finds.
fn has_words(mappings: &Mappings, path: &str) -> bool {
    matches!(
        fields::lookup(mappings, path),
        Some(FieldType::Text(_) | FieldType::Keyword)
    )
}

/// Whether a word that `documents` have is common by `cutoff`.
fn is_common(documents: u64, cutoff: f32, searcher: &Searcher) -> bool {
    let of_all = searcher.segment_readers().iter();
    let of_all: u64 = of_all.map(|reader| u64::from(reader.max_doc())).sum();
    let [with_word, of_all]: [f32; 2] = [documents, of_all].map(AsPrimitive::as_);
    let share: i32 = (cutoff * of_all).ceil().as_();
    (cutoff >= 1.0 && with_word > cutoff)
        || i64::try_from(documents).unwrap_or(i64::MAX) > share.into()
}

/// `clauses` of which a document needs `least`, or all. One that has to match stands for itself.
fn together(mut clauses: Vec<Query>, least: usize, all: bool, boost: f32) -> Query {
    if clauses.len() == 1 && (all || least < 2) {
        match &mut clauses[0] {
            Query::Term { boost: own, .. } | Query::ConstantScore { boost: own, .. } => {
                *own *= boost;
            }
            Query::Bool(inner) => inner.boost *= boost,
            _ => {}
        }
        return clauses.remove(0);
    }
    let (must, should) = if all {
        (clauses, Vec::new())
    } else {
        (Vec::new(), clauses)
    };
    Query::Bool(Bool {
        must,
        should,
        minimum_should_match: (least > 0).then(|| least.to_string()),
        boost,
        ..Bool::default()
    })
}

#[cfg(test)]
mod tests;
