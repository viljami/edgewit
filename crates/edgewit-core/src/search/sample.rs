//! A document that an index does not have, for a script to be tried on (`_scripts/painless/_execute`, ADR 0488).

use std::io;

use edgewit_painless::value::Value;
use tantivy::{DocId, DocSet as _, Searcher, query::EnableScoring};

use super::{
    aliased,
    compile::{Context, Place, compile},
    query::Query,
    scripted::Scripted,
};
use crate::{
    catalog::IndexMeta,
    document::{self, Rules},
    error::IndexError,
    fields,
    painless::{Definition, For},
    store::memory,
};

/// The id that the document has.
const ID: &str = "_id";
/// Its place among the documents.
const FIRST: DocId = 0;

/// A document, and the query whose score a script reads.
pub struct Sample {
    /// Its JSON.
    pub document: String,
    pub query: Option<Query>,
}

/// What `script` gives for the document of `sample`, were it in the index of `meta`.
///
/// # Errors
///
/// Those of the script and the query, and those of writing the document.
pub fn run(
    meta: &IndexMeta,
    sample: &Sample,
    script: (&Definition, For),
) -> Result<Value, IndexError> {
    let mut memory = memory::empty()?;
    let schema = memory.schema();
    let nobody = memory::empty()?.searcher()?;
    let now = super::now();
    {
        let ctx = Place::of(meta).context(&meta.mappings, (&nobody, schema), now);
        let document = document::parse(sample.document.as_bytes())?;
        document::check(&Rules::for_query(&ctx), ID, &document)?;
    }
    let values = fields::indexed(&meta.mappings, ID, &sample.document);
    memory.add_whole(ID, &sample.document, &values)?;
    let searcher = memory.searcher()?;
    let ctx = Place::of(meta).context(&meta.mappings, (&searcher, schema), now);
    let (definition, context) = script;
    let script = Scripted::on(&ctx, definition, context)?;
    let score = match &sample.query {
        Some(query) if script.needs_score() => score(&ctx, &searcher, query)?,
        _ => 0.0,
    };
    match searcher.segment_readers() {
        [reader, ..] => script.on_documents(reader).run(FIRST, score),
        [] => Ok(Value::Null),
    }
}

/// The score of the document for `query`; 0 if it does not match.
fn score(ctx: &Context<'_>, searcher: &Searcher, query: &Query) -> Result<f64, IndexError> {
    let failed = |why: tantivy::TantivyError| IndexError::from(io::Error::other(why));
    let query = aliased::query(query, ctx.mappings, Some(ctx.names));
    let weight = compile(&query, ctx)?
        .weight(EnableScoring::enabled_from_searcher(searcher))
        .map_err(failed)?;
    let mut score = 0.0;
    for reader in searcher.segment_readers() {
        let mut scorer = weight.scorer(reader, 1.0).map_err(failed)?;
        if scorer.doc() == FIRST {
            score = f64::from(scorer.score());
        }
    }
    crate::stop::check()?;
    Ok(score)
}
