//! `percolate` (ADR 0240): the documents whose saved query, in a `percolator` field, matches a document that the request
//! gives. <https://docs.opensearch.org/3.10/query-dsl/specialized/percolate/>

use std::sync::Arc;

use tantivy::{
    DocAddress, Score,
    query::{BooleanQuery, Occur, TermSetQuery},
};

use super::{
    column::Columns,
    compile::{Compiled, Context, compile as compile_one, keyword_term},
    describe::boosted,
    gathered::Gathering,
    nested::{candidates, levels},
};
use crate::{error::IndexError, mapping::Mappings, stop::Pace};

pub use check::check;
pub use parse::parse;
pub use words::words_of;

/// The query of a request.
#[derive(Debug, Clone, PartialEq)]
pub struct Percolate {
    /// The field with the saved queries.
    pub field: String,
    /// What tells its slots from those of another `percolate` query.
    pub name: Option<String>,
    /// The documents to match, as JSON.
    pub documents: Vec<Arc<str>>,
    /// Without effect on the scores, as in OpenSearch; `_validate/query` shows it.
    pub boost: f32,
}

/// The documents of the shard of `ctx` whose saved query matches one of the documents of `query`, each with its best score.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field that is no `percolator`, those of the documents, which the mapping must
/// take, and those of the saved queries.
pub fn compile(ctx: &Context<'_>, query: &Percolate) -> Result<Compiled, IndexError> {
    let documents = Documents::read(ctx, query)?;
    let mut found = Gathering::new(ctx.searcher, "PercolateQuery").unboosted();
    let scope = ctx.nesting.scope().map_or("", |objects| objects.path());
    if !levels(ctx.mappings, scope, &query.field).is_empty() {
        // The saved queries are in objects that this one does not look at.
        return Ok(Box::new(found.finish()?));
    }
    let mut pace = Pace::default();
    for at in tried(ctx, query, &documents)? {
        if pace.late() {
            break;
        }
        let Some(saved) = saved::at(ctx, at, &query.field)? else {
            continue;
        };
        let mut best: Option<Score> = None;
        documents.each_match(ctx, &saved, !ctx.nesting.is_unscored(), &mut |_, score| {
            best = Some(best.map_or(score, |best| best.max(score)));
        })?;
        if let Some(score) = best {
            found.add(at, score);
        }
    }
    Ok(Box::new(found.finish()?))
}

/// `query` as Lucene shows it, but for how it finds the saved queries to try.
#[must_use]
pub fn describe(mappings: &Mappings, query: &Percolate) -> String {
    let mut sources = query.documents.join("\n");
    sources.push('\n');
    let field = mappings.target(&query.field);
    let shown = format!("PercolateQuery{{document_sources={{{sources}}},inner={{{field}}}}}");
    boosted(shown, query.boost)
}

/// The documents of the shard whose saved query may match one of `documents`, in order.
fn tried(
    ctx: &Context<'_>,
    query: &Percolate,
    documents: &Documents,
) -> Result<Vec<DocAddress>, IndexError> {
    let terms = documents.words.iter();
    let terms = terms.map(|word| keyword_term(ctx, &query.field, word));
    let mut clauses: Vec<(Occur, Compiled)> =
        vec![(Occur::Must, Box::new(TermSetQuery::new(terms)))];
    for clause in ctx.nesting.all_match() {
        clauses.push((Occur::Must, compile_one(clause, &ctx.unscored())?));
    }
    let mut found = candidates::matches_of(ctx, &BooleanQuery::new(clauses))?;
    // A document that lacks a word they need spares reading them, which is most of the work.
    let readers = ctx.searcher.segment_readers().iter();
    let columns = readers.map(|reader| Columns::open(reader, &query.field));
    let columns = columns
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
    let mut needed = Vec::new();
    found.retain(|at| {
        needed.clear();
        needed.extend(columns[at.segment_ord as usize].numbers(at.doc_id));
        documents.have(&needed)
    });
    Ok(found)
}

mod as_text;
mod check;
mod documents;
mod parse;
pub mod saved;
pub mod shown;
mod words;

pub use documents::Documents;
