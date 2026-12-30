//! What an object scores when each clause that matches it scores the same for every object.

use num_traits::AsPrimitive;
use tantivy::{DocId, Score};

use super::{
    Plan, Segment,
    check::{Check, Known, check, least},
    inside::Scored,
    texts::{self, on_objects},
};
use crate::{
    fields,
    mapping::Mappings,
    search::{
        bm25::f32_of,
        boosting::lowered,
        compile::Context,
        dis_max::best,
        function_score::{FunctionScore, Modes},
        nested::{Nested, candidates, levels},
        query::{Bool, Query},
        rewrite::Method,
    },
    stop,
};

/// The score of the objects that a query matches.
pub enum Worth {
    Same(Score),
    /// Of a text query, by its place in [`Texts`](super::texts::Texts).
    Text(usize),
    /// A `bool`: the scores of its `must` clauses, and of the `should` clauses that match, each with the place of its
    /// check.
    Sum(Vec<Self>, Vec<(usize, Self)>),
    /// A `dis_max`: the best of its queries, each with the place of its check, and so much of the others.
    Best(Vec<(usize, Self)>, Score),
    /// A `boosting`: its positive query, the place of the check of the negative one, by which the score is lowered, and the
    /// boost.
    Lowered(Box<Self>, usize, Score, Score),
    /// A `function_score`: its query, the functions, and how their scores make one.
    Rescored(Box<Self>, Vec<Function>, Modes),
    /// A `nested`: its place among the plans inside, and its boost.
    Inside(usize, Score),
}

/// A function that scores an object: the place of the check of its filter, and that of the function in the plan.
type Function = (Option<usize>, usize);

/// An object that matches, in a document of a segment.
pub struct At<'a> {
    pub plan: &'a Plan,
    pub segment: &'a Segment,
    /// Which objects of the document meet each check, a bit for each.
    pub met: &'a [u64],
    /// What the objects of each plan inside score.
    pub inside: &'a [Scored],
    pub doc: DocId,
    /// Its place among those of the document.
    pub place: usize,
    /// The first object of the document in the segment.
    pub first: DocId,
}

impl At<'_> {
    fn is_met(&self, check: usize) -> bool {
        self.met[check] >> self.place & 1 == 1
    }

    /// Its number in the segment.
    fn object(&self) -> DocId {
        let place: DocId = self.place.as_();
        self.first + place
    }

    /// What the functions that take the object give it, each with its weight.
    fn functions(
        &self,
        functions: &[Function],
    ) -> impl Iterator<Item = tantivy::Result<(f64, f64)>> {
        let object = self.object();
        let taken = functions
            .iter()
            .filter(|(check, _)| check.is_none_or(|check| self.is_met(check)));
        taken.filter_map(move |(_, place)| {
            let leaf = self.segment.functions.get(*place)?;
            let weight = f64::from(self.plan.functions[*place].1.unwrap_or(1.0));
            // None of them looks at the score of the query.
            Some(
                leaf.score(object, 0.0)
                    .map(|score| (score * weight, weight)),
            )
        })
    }
}

impl Worth {
    pub fn score(&self, at: &At<'_>) -> Score {
        match self {
            Self::Same(score) => *score,
            Self::Text(text) => at.segment.texts[*text].score(at.place),
            Self::Sum(must, should) => {
                let should = should.iter().filter(|(check, _)| at.is_met(*check));
                let sum = |clauses: &mut dyn Iterator<Item = &Self>| {
                    let scores = clauses.map(|clause| f64::from(clause.score(at)));
                    f32_of(scores.fold(0.0, |sum, score| sum + score))
                };
                // Two sums, rounded each, as `boolean` adds them.
                sum(&mut must.iter()) + sum(&mut should.map(|(_, clause)| clause))
            }
            Self::Best(queries, tie_breaker) => {
                let met = queries.iter().filter(|(check, _)| at.is_met(*check));
                let scores = met.map(|(_, query)| query.score(at));
                best(scores, f64::from(*tie_breaker))
            }
            Self::Lowered(positive, negative, by, boost) => {
                let is_lowered = at.is_met(*negative);
                lowered(positive.score(at), is_lowered.then_some(*by), *boost)
            }
            Self::Inside(place, boost) => {
                let inside = at.segment.inside(*place, at.doc, at.place);
                let scores = at.inside[*place].iter();
                let scores = scores.filter(|(object, _)| inside.contains(object));
                let scores: Vec<Score> = scores.map(|(_, score)| *score).collect();
                at.plan.inside[*place].join(&scores) * boost
            }
            Self::Rescored(query, functions, modes) => {
                let score = query.score(at);
                if functions.is_empty() {
                    return score;
                }
                let joined = modes.join(score, at.functions(functions), at.object());
                joined.unwrap_or_else(|error| {
                    stop::fail(error);
                    0.0
                })
            }
        }
    }
}

/// Reads what the inner query of a `nested` query scores.
pub struct Reading<'a> {
    pub ctx: &'a Context<'a>,
    pub nested: &'a Nested,
    pub known: &'a mut Known,
    /// The checks so far, to which those of `should` clauses come.
    pub checks: &'a mut Vec<Check>,
    /// Whether the scores depend on how many objects have the words of a text.
    pub is_weighed: bool,
}

impl Reading<'_> {
    /// What the objects that `query` matches score with `boost`, or `None` when that takes more than the clauses that
    /// match, such as the words of a text.
    pub fn worth(&mut self, query: &Query, boost: Score) -> Option<Worth> {
        if let Query::Bool(bool) = query {
            return self.sum(bool, boost * bool.boost);
        }
        if let Query::DisMax {
            queries,
            tie_breaker,
            boost: own,
        } = query
        {
            let mut parts = Vec::with_capacity(queries.len());
            for query in queries {
                let check = self.check(query)?;
                parts.push((check, self.worth(query, boost * own)?));
            }
            return Some(Worth::Best(parts, *tie_breaker));
        }
        if let Query::Boosting(query) = query {
            let positive = self.worth(&query.positive, 1.0)?;
            let negative = self.check(&query.negative)?;
            let boost = boost * query.boost;
            return Some(Worth::Lowered(
                Box::new(positive),
                negative,
                query.negative_boost,
                boost,
            ));
        }
        if let Query::FunctionScore(query) = query {
            return self.rescored(query, boost * query.boost);
        }
        if let Query::Nested(nested) = query {
            let path = &self.nested.path;
            let place = self.known.scored(self.ctx, path, nested, self.is_weighed)?;
            return Some(Worth::Inside(place, boost * nested.boost));
        }
        if texts::field(self.ctx, query).is_some() {
            let text = self.known.texts.place(self.ctx, query)?;
            self.known.texts.boost(text, boost);
            return Some(Worth::Text(text));
        }
        same(self.ctx.mappings, query).map(|own| Worth::Same(own * boost))
    }

    /// The place of what `query` asks.
    fn check(&mut self, query: &Query) -> Option<usize> {
        let check = check(self.ctx, &self.nested.path, query, self.known)?;
        self.checks.push(check);
        Some(self.checks.len() - 1)
    }

    fn rescored(&mut self, query: &FunctionScore, boost: Score) -> Option<Worth> {
        let ctx = &on_objects(self.ctx);
        let path = &self.nested.path;
        let is_other = |field: &str| {
            let is_mapped = fields::lookup(ctx.mappings, field).is_some();
            is_mapped && levels(ctx.mappings, "", field).last() != Some(&path.as_str())
        };
        if query.fields().any(is_other) {
            return None;
        }
        let mut functions = Vec::with_capacity(query.functions.len());
        for function in &query.functions {
            let filter = match function.filter() {
                Some(filter) => Some(self.check(filter)?),
                None => None,
            };
            let source = function.rule.on(ctx).ok()?;
            if !source.is_of_values() {
                return None;
            }
            self.known.functions.push((source, function.weight));
            functions.push((filter, self.known.functions.len() - 1));
        }
        let scored = self.worth(&query.query, boost)?;
        Some(Worth::Rescored(Box::new(scored), functions, query.modes()))
    }

    fn sum(&mut self, bool: &Bool, boost: Score) -> Option<Worth> {
        let has = |clauses: &[Query]| !clauses.is_empty();
        if ![&bool.must, &bool.filter, &bool.must_not, &bool.should]
            .into_iter()
            .any(|clauses| has(clauses))
        {
            return Some(Worth::Same(boost));
        }
        let mut must = Vec::new();
        for query in &bool.must {
            if texts::field(self.ctx, query).is_some()
                && let Some(parts) = self.known.texts.all_parts(self.ctx, query)
            {
                must.extend(self.boosted(parts, boost).into_iter().map(Worth::Text));
                continue;
            }
            match self.worth(query, boost)? {
                Worth::Sum(inner, rest) if rest.is_empty() && is_plain(query) => must.extend(inner),
                worth => must.push(worth),
            }
        }
        let mut should = Vec::new();
        for query in &bool.should {
            if let Query::Match(words) = query
                && texts::field(self.ctx, query).is_some()
                && let Some(parts) = self.known.texts.parts(self.ctx, words, query)
            {
                for part in self.boosted(parts, boost) {
                    self.checks.push(Check::Text(part));
                    should.push((self.checks.len() - 1, Worth::Text(part)));
                }
                continue;
            }
            let at = self.check(query)?;
            match self.worth(query, boost)? {
                Worth::Sum(all, inner) if all.is_empty() && is_any(query) => should.extend(inner),
                worth => should.push((at, worth)),
            }
        }
        Some(Worth::Sum(must, should))
    }

    /// The text queries at `parts`, whose scores count `boost` times.
    fn boosted(&mut self, parts: Vec<usize>, boost: Score) -> Vec<usize> {
        for part in &parts {
            self.known.texts.boost(*part, boost);
        }
        parts
    }
}

/// Whether Lucene takes the clauses of `query`, a `bool` in `must`, into the one around it.
fn is_plain(query: &Query) -> bool {
    matches!(query, Query::Bool(bool) if bool.boost.to_bits() == 1.0_f32.to_bits() && !bool.must.is_empty())
}

/// Whether Lucene takes the clauses of `query`, a `bool` in `should`, into the one around it.
fn is_any(query: &Query) -> bool {
    matches!(query, Query::Bool(bool)
        if least(bool) <= 1 && bool.boost.to_bits() == 1.0_f32.to_bits() && bool.filter.is_empty() && bool.must_not.is_empty())
}

/// The boost of `query` when that is all it scores.
fn same(mappings: &Mappings, query: &Query) -> Option<Score> {
    match query {
        Query::MatchAll { boost }
        | Query::ConstantScore { boost, .. }
        | Query::Exists { boost, .. } => Some(*boost),
        Query::Term { boost, .. } | Query::Terms { boost, .. } => {
            (!candidates::is_weighed(mappings, query)).then_some(*boost)
        }
        Query::Range(range) => Some(range.boost),
        Query::TermPattern(pattern) => Some(pattern.boost),
        // A score of its own would be that of a text.
        Query::Fuzzy(query) if query.options.rewrite.is_some_and(Method::is_constant) => {
            Some(query.boost * query.fields.first()?.1)
        }
        Query::MatchNone | Query::Ids { .. } => Some(0.0),
        _ => None,
    }
}
