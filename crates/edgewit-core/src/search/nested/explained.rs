//! How a `nested` query scores one document: the best of its objects that match, or the worst where that counts, as
//! Lucene's `ToParentBlockJoinQuery` explains it.

use tantivy::{
    DocAddress, DocId, Score,
    query::{EnableScoring, Explanation},
};

use super::{Nested, ScoreMode, address, joined::Joined, matches, objects};
use crate::{
    error::IndexError,
    search::{
        compile::{Compiled, Context},
        explain::{
            boosted,
            told::{self, Told},
        },
        query::Query,
    },
};

/// The documents of `query`, added to `joined`, with the explanation of the one at `explained`.
///
/// # Errors
///
/// Those of [`super::compile`].
pub fn compile(
    ctx: &Context<'_>,
    query: &Nested,
    mut joined: Joined,
    explained: DocAddress,
) -> Result<Compiled, IndexError> {
    let filter = told::filtering(&Query::Nested(query.clone()), ctx);
    // Which objects there are is not known yet, so none of them is explained.
    let ctx = &Context {
        explained: None,
        ..*ctx
    };
    let read = objects::Reading {
        query,
        scored: !ctx.nesting.unscored && query.score_mode != ScoreMode::None,
        scripted: false,
        shown: None,
    };
    let mut whole = None;
    objects::each(ctx, &read, None, &mut |ctx, objects| {
        let all = matches(ctx, &query.query)?;
        joined.add(objects, &all);
        let of_one = all
            .into_iter()
            .filter(|(object, _)| objects.parent(*object) == explained);
        let of_one: Vec<(DocId, Score)> = of_one.collect();
        if !of_one.is_empty() {
            let count = objects
                .parents()
                .filter(|parent| *parent == explained.doc_id);
            whole = Some(explanation(ctx, query, &of_one, count.count())?);
        }
        Ok(())
    })?;
    joined.documents.sort();
    let documents = Box::new(joined.documents.finish()?);
    Ok(match whole {
        Some(whole) => Box::new(Told::whole(documents, filter, whole)),
        None => documents,
    })
}

/// How the objects `found` of a document, which has `count` of them, make its score.
fn explanation(
    ctx: &Context<'_>,
    query: &Nested,
    found: &[(DocId, Score)],
    count: usize,
) -> Result<Explanation, IndexError> {
    let score = query.score_mode.join(found.iter().map(|(_, score)| *score));
    let mut whole = Explanation::new_with_string(
        format!(
            "Score based on {} child docs in range from 0 to {}, using score mode {}",
            found.len(),
            count.saturating_sub(1),
            query.score_mode.shown()
        ),
        score * query.boost,
    );
    let is_worst = query.score_mode == ScoreMode::Min;
    let shown = found.iter().copied().reduce(|best, next| {
        let is_better = if is_worst {
            next.1 < best.1
        } else {
            next.1 > best.1
        };
        if is_better { next } else { best }
    });
    if let Some((object, score)) = shown {
        whole.add_detail(of_object(ctx, query, object, score)?);
    }
    Ok(boosted::explained(whole, query.boost))
}

/// How the object `object` scores `score`.
fn of_object(
    ctx: &Context<'_>,
    query: &Nested,
    object: DocId,
    score: Score,
) -> Result<Explanation, IndexError> {
    let filter = match &*query.query {
        // Lucene has the objects among the documents, and finds those of the path.
        Query::MatchAll { .. } => format!("_nested_path:{}", query.path),
        inner if ctx.nesting.unscored || query.score_mode == ScoreMode::None => {
            told::filtering(inner, ctx)
        }
        inner => {
            let ctx = &Context {
                explained: Some(address(object)),
                ..*ctx
            };
            let io = |err: tantivy::TantivyError| IndexError::from(std::io::Error::other(err));
            let weight = crate::search::compile::compile(inner, ctx)?
                .weight(EnableScoring::enabled_from_searcher(ctx.searcher))
                .map_err(io)?;
            let segment = ctx.searcher.segment_reader(0);
            return weight.explain(segment, object).map_err(io);
        }
    };
    Ok(told::constant(&filter, score))
}

impl ScoreMode {
    /// What Lucene calls it.
    const fn shown(self) -> &'static str {
        match self {
            Self::Avg => "Avg",
            Self::Sum => "Total",
            Self::Min => "Min",
            Self::Max => "Max",
            Self::None => "None",
        }
    }
}
