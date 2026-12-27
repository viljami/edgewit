//! The documents or objects of a bucket, as the queries of the buckets it is in, by the level of objects they are about.
//! A `nested` leads to the objects in the documents, a `reverse_nested` back.

use serde_json::{Value, json};

use crate::{
    aggs::request::AggKind,
    search::{
        nested::{Nested, ScoreMode, inner_hits::InnerHits, is_under},
        query::{Bool, Query},
    },
};

/// A query, or how a request says it.
pub trait Condition: Clone {
    /// Which of the objects of a `nested` query to show, and how.
    type Hits;

    /// What matches every one of `these`.
    fn all(these: Vec<Self>) -> Self;

    /// What has objects at `path` that match `query`.
    fn inside(path: &str, query: Self, hits: Option<Self::Hits>) -> Self;
}

impl Condition for Query {
    type Hits = InnerHits;

    fn all(mut these: Vec<Self>) -> Self {
        match these.len() {
            0 => Self::MatchAll { boost: 1.0 },
            1 => these.remove(0),
            _ => Self::Bool(Bool {
                filter: these,
                boost: 1.0,
                ..Bool::default()
            }),
        }
    }

    fn inside(path: &str, query: Self, hits: Option<InnerHits>) -> Self {
        Self::Nested(Nested {
            path: path.to_owned(),
            query: Box::new(query),
            score_mode: ScoreMode::None,
            ignore_unmapped: true,
            inner_hits: hits.map(Box::new),
            boost: 1.0,
        })
    }
}

impl Condition for Value {
    type Hits = Self;

    fn all(mut these: Vec<Self>) -> Self {
        match these.len() {
            0 => json!({"match_all": {}}),
            1 => these.remove(0),
            _ => json!({"bool": {"filter": these}}),
        }
    }

    fn inside(path: &str, query: Self, hits: Option<Self>) -> Self {
        let mut nested =
            json!({"path": path, "query": query, "score_mode": "none", "ignore_unmapped": true});
        if let Some(hits) = hits {
            nested["inner_hits"] = hits;
        }
        json!({ "nested": nested })
    }
}

/// Objects at a path, and what they match.
#[derive(Debug, Clone, PartialEq)]
pub struct Level<C> {
    pub path: String,
    conditions: Vec<C>,
}

impl<C: Condition> Level<C> {
    #[must_use]
    pub fn query(&self) -> C {
        C::all(self.conditions.clone())
    }
}

/// See the module.
#[derive(Debug, Clone, PartialEq)]
pub struct Scope<C> {
    /// What the documents match.
    documents: Vec<C>,
    /// The objects in them, in which the next ones are.
    objects: Vec<Level<C>>,
}

impl<C> Default for Scope<C> {
    fn default() -> Self {
        Self {
            documents: Vec::new(),
            objects: Vec::new(),
        }
    }
}

impl<C: Condition> Scope<C> {
    /// Those of them that match `condition`.
    #[must_use]
    pub fn with(&self, condition: C) -> Self {
        let mut scope = self.clone();
        let last = scope.objects.last_mut();
        last.map_or(&mut scope.documents, |level| &mut level.conditions)
            .push(condition);
        scope
    }

    /// The objects at `path` in them.
    #[must_use]
    pub fn enter(&self, path: &str) -> Self {
        let mut scope = self.clone();
        scope.objects.push(Level {
            path: path.to_owned(),
            conditions: Vec::new(),
        });
        scope
    }

    /// What they are in: the objects at `path`, or the documents.
    #[must_use]
    pub fn leave(&self, path: Option<&str>) -> Self {
        let mut scope = self.clone();
        while let Some(level) = scope
            .objects
            .pop_if(|level| path.is_none_or(|path| level.path != path))
        {
            let has = C::inside(&level.path, level.query(), None);
            let above = scope.objects.last().map_or("", |level| &level.path);
            if let Some(path) = path.filter(|path| is_under(path, above)) {
                // The way down passed it by.
                scope = scope.enter(path);
            }
            scope = scope.with(has);
        }
        scope
    }

    /// Where an aggregation of `kind` leads from them, when that is to objects or back.
    #[must_use]
    pub fn to(&self, kind: &AggKind) -> Option<Self> {
        match kind {
            AggKind::Nested(path) => Some(self.enter(path)),
            AggKind::ReverseNested(path) => Some(self.leave(path.as_deref())),
            _ => None,
        }
    }

    /// The queries that the documents match.
    #[must_use]
    pub fn conditions(&self) -> Vec<C> {
        self.leave(None).documents
    }

    /// The levels of the objects; empty for documents.
    #[must_use]
    pub fn levels(&self) -> &[Level<C>] {
        &self.objects
    }

    /// The queries of the documents, and a last one that shows the objects as `hits` says, inside those they are in as
    /// `outer` says.
    #[must_use]
    pub fn showing(&self, hits: C::Hits, outer: impl Fn() -> C::Hits) -> Vec<C> {
        let mut found: Option<C> = None;
        let mut hits = Some(hits);
        for level in self.objects.iter().rev() {
            let mut conditions = level.conditions.clone();
            conditions.extend(found);
            let shown = hits.take().unwrap_or_else(&outer);
            found = Some(C::inside(&level.path, C::all(conditions), Some(shown)));
        }
        let mut all = self.documents.clone();
        all.extend(found);
        all
    }
}

#[cfg(test)]
mod tests;
