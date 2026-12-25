//! A `nested` query inside another: a plan for the objects that are in those of the other (ADR 0281).

use tantivy::{DocId, Score};

use super::{Plan, on_objects, segment::Segment};
use crate::search::{
    compile::Context,
    nested::{Nested, ScoreMode, is_mapped, is_under, levels},
};

/// The objects of a document that match, by their places in it, with their scores.
pub type Scored = Vec<(usize, Score)>;

/// The query on the objects inside.
pub struct Inside {
    /// The query it is made of, which tells it from others.
    pub of: *const Nested,
    /// The `nested` fields from that of the objects around it to its own.
    pub levels: Vec<String>,
    pub plan: Plan,
    /// How the scores of the objects make one, or `None` when nobody reads them.
    mode: Option<ScoreMode>,
}

impl Inside {
    /// `nested` on the objects in those at `outer`; `None` when columns cannot answer it, or when it has an error.
    pub fn new(
        ctx: &Context<'_>,
        outer: &str,
        nested: &Nested,
        (is_scored, is_weighed): (bool, bool),
    ) -> Option<Self> {
        if !is_under(&nested.path, outer) || !is_mapped(ctx, nested).ok()? {
            return None;
        }
        let is_scored = is_scored && nested.score_mode != ScoreMode::None;
        let inner = levels(ctx.mappings, outer, &nested.path);
        let levels = std::iter::once(outer).chain(inner);
        Some(Self {
            of: std::ptr::from_ref(nested),
            levels: levels.map(str::to_owned).collect(),
            plan: on_objects(ctx, nested, is_scored, is_scored && is_weighed)?,
            mode: is_scored.then_some(nested.score_mode),
        })
    }

    /// The objects of `doc` that match, when their scores count.
    pub fn scores(&self, segment: &Segment, doc: DocId) -> Scored {
        match self.mode {
            Some(_) => {
                let count = segment.count(doc).unwrap_or_default();
                self.plan.scores(segment, doc, count)
            }
            None => Vec::new(),
        }
    }

    /// What `scores`, those of the objects in one, make.
    pub fn join(&self, scores: &[Score]) -> Score {
        self.mode
            .map_or(0.0, |mode| mode.join(scores.iter().copied()))
    }
}
