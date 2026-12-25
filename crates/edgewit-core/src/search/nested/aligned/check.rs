//! What a query asks of an object, for the columns to answer.

use super::{
    inside::Inside,
    texts::{self, Texts},
    words::{self, Words},
};
use crate::search::{
    column::Test,
    compile::{Context, tested},
    function_score::leaf::Source,
    minimum::minimum_should_match,
    nested::{Nested, levels},
    query::{Bool, Query},
};

/// What the inner query asks of an object.
pub enum Check {
    Every,
    /// One of the tests of a field.
    Value(usize, Vec<Test>),
    /// One of the keywords of a field that a query looks for.
    Words(usize, Words),
    /// Words of a text, by its place in [`Texts`].
    Text(usize),
    All(Vec<Self>),
    Any(Vec<Self>),
    /// At least so many of them.
    Least(usize, Vec<Self>),
    Not(Box<Self>),
    /// An object in it meets a `nested` query, by its place in [`Known`].
    Inside(usize),
}

/// What the checks of a plan read.
#[derive(Default)]
pub struct Known {
    pub fields: Vec<String>,
    pub texts: Texts,
    /// The functions of `function_score` queries, each with its weight.
    pub functions: Vec<(Source, Option<f32>)>,
    pub inside: Vec<Inside>,
}

impl Known {
    /// The place of `field` among those read.
    fn place(&mut self, field: &str) -> usize {
        let place = self.fields.iter().position(|known| known == field);
        place.unwrap_or_else(|| {
            self.fields.push(field.to_owned());
            self.fields.len() - 1
        })
    }

    /// The place of `nested`, on the objects in those at `path`, whose scores nobody reads yet.
    fn inside(&mut self, ctx: &Context<'_>, path: &str, nested: &Nested) -> Option<usize> {
        let known = self.known(nested);
        known.or_else(|| Some(self.add(Inside::new(ctx, path, nested, (false, false))?)))
    }

    fn known(&self, nested: &Nested) -> Option<usize> {
        let mut inside = self.inside.iter();
        inside.position(|inside| std::ptr::eq(inside.of, nested))
    }

    fn add(&mut self, inside: Inside) -> usize {
        self.inside.push(inside);
        self.inside.len() - 1
    }

    /// The place of `nested` with its scores, which depend on its words when `is_weighed`.
    pub fn scored(
        &mut self,
        ctx: &Context<'_>,
        path: &str,
        nested: &Nested,
        is_weighed: bool,
    ) -> Option<usize> {
        let inside = Inside::new(ctx, path, nested, (true, is_weighed))?;
        let Some(place) = self.known(nested) else {
            return Some(self.add(inside));
        };
        self.inside[place] = inside;
        Some(place)
    }
}

/// What `query` asks of an object at `path`; `None` when columns cannot tell, or when it has an error.
pub fn check(ctx: &Context<'_>, path: &str, query: &Query, known: &mut Known) -> Option<Check> {
    let mut all = |queries: &[Query]| -> Option<Vec<Check>> {
        let checks = queries.iter().map(|query| check(ctx, path, query, known));
        checks.collect()
    };
    match query {
        Query::MatchAll { .. } => Some(Check::Every),
        Query::MatchNone => Some(Check::Any(Vec::new())),
        Query::Ids { values, .. } if values.is_empty() => Some(Check::Any(Vec::new())),
        Query::DisMax { queries, .. } => all(queries).map(Check::Any),
        Query::ConstantScore { filter, .. } => check(ctx, path, filter, known),
        // With a least score, what matches depends on the scores.
        Query::FunctionScore(scored) if scored.min_score.is_none() => {
            check(ctx, path, &scored.query, known)
        }
        Query::Boosting(query) => check(ctx, path, &query.positive, known),
        Query::Nested(nested) => known.inside(ctx, path, nested).map(Check::Inside),
        Query::Bool(bool) => {
            let mut every = all(&bool.must)?;
            every.extend(all(&bool.filter)?);
            let should = all(&bool.should)?;
            match least(bool) {
                0 => {}
                _ if should.is_empty() => return None,
                1 => every.push(Check::Any(should)),
                least => every.push(Check::Least(least, should)),
            }
            if !bool.must_not.is_empty() {
                every.push(Check::Not(Box::new(Check::Any(all(&bool.must_not)?))));
            }
            Some(Check::All(every))
        }
        _ => {
            let is_own = |field| levels(ctx.mappings, "", field).last() == Some(&path);
            if let Some(field) = texts::field(ctx, query) {
                return is_own(field).then(|| known.texts.place(ctx, query).map(Check::Text))?;
            }
            if let Some((field, words)) = words::of(ctx, query) {
                return is_own(field).then(|| Check::Words(known.place(field), words));
            }
            if let Some((field, words)) = words::of_text(ctx, query) {
                if !is_own(field) {
                    return None;
                }
                if words.is_empty() {
                    return Some(Check::Any(Vec::new()));
                }
                let place = known.texts.place_any(ctx, query, field, words);
                return place.map(Check::Text);
            }
            let (field, tests) = tested::tests(ctx, query)?;
            is_own(field).then(|| Check::Value(known.place(field), tests))
        }
    }
}

/// How many `should` clauses of `bool` must match.
pub fn least(bool: &Bool) -> usize {
    match &bool.minimum_should_match {
        Some(spec) => minimum_should_match(spec, bool.should.len()),
        None => {
            usize::from(bool.must.is_empty() && bool.filter.is_empty() && !bool.should.is_empty())
        }
    }
}
