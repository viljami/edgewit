//! What the clauses of a query say of themselves in an explanation: a clause without parts is its query as Lucene shows
//! it, a `filter` clause that and nothing of its score, and a `nested` query the best of a document's objects.

use std::collections::HashSet;

use tantivy::{
    DocId, Score, SegmentReader,
    query::{
        AllQuery, ConstScoreQuery, EmptyQuery, EnableScoring, Explanation, Query as TantivyQuery,
        Scorer, Weight,
    },
};

use super::{executed, original, tree, unboosted};
use crate::{
    error::IndexError,
    fields,
    mapping::FieldType,
    search::{
        bm25::TextQuery,
        boolean::SumBool,
        compile::{self, Compiled, Context},
        describe::{boosted, describe, expanded, is_boolean},
        minimum::minimum_should_match,
        query::{Bool, Query},
    },
};

/// What says of every clause that a document must match, and that does not score.
pub const REQUIRED: &str = "match on required clause, product of:";

/// The start of the name of a query that matches every document.
pub const EVERY: &str = "*:*";

/// A clause that an explanation shows.
#[derive(Debug)]
pub struct Told {
    pub query: Compiled,
    /// What it is called where its own explanation has no parts; `None` for what gives itself a name.
    name: Option<String>,
    /// What it is called where it only filters.
    pub filter: String,
    /// The whole explanation of the document it was compiled for.
    whole: Option<Explanation>,
}

impl Told {
    /// `query`, whose explanation is `whole`.
    pub fn whole(query: Compiled, filter: String, whole: Explanation) -> Self {
        Self {
            query,
            name: None,
            filter,
            whole: Some(whole),
        }
    }
}

/// `query` compiled, with its name when `ctx` is for an explanation.
///
/// # Errors
///
/// Those of the query.
pub fn compile(query: &Query, ctx: &Context<'_>) -> Result<Compiled, IndexError> {
    Ok(named(ctx, query, compile::untimed(query, ctx)?))
}

/// `compiled`, which `query` became, with its name for an explanation, when `ctx` is for one.
pub fn named(ctx: &Context<'_>, query: &Query, compiled: Compiled) -> Compiled {
    let has_parts = compiled.downcast_ref::<SumBool>().is_some()
        || compiled.downcast_ref::<TextQuery>().is_some()
        || compiled.downcast_ref::<EmptyQuery>().is_some();
    if ctx.explained.is_none() || has_parts || compiled.downcast_ref::<Told>().is_some() {
        return compiled;
    }
    Box::new(Told {
        name: name(query, ctx),
        filter: filtering(query, ctx),
        query: compiled,
        whole: None,
    })
}

/// What `query` is called where it scores.
pub fn name(query: &Query, ctx: &Context<'_>) -> Option<String> {
    Some(match query {
        // Lucene shows nothing for a `knn`, so what found it is said; and for a query of related documents, the id they
        // share; for a `percolate`, its name.
        Query::Knn(_) | Query::Related(_) | Query::Percolate(_) | Query::FunctionScore(_) => {
            return None;
        }
        Query::ScriptScore(query) if query.is_painless() => return None,
        Query::ConstantScore { filter, boost } => {
            let filter = match &**filter {
                // It is the same query here, though only some of it counts.
                Query::Boosting(_) => of_leaf(filter, ctx),
                filter => filtering(filter, ctx),
            };
            executed(&boosted(format!("ConstantScore({filter})"), *boost))
        }
        _ => executed(&shown(query, ctx)),
    })
}

/// What `query` is called where nothing reads its score: Lucene drops its boosts, and what only scores.
pub fn filtering(query: &Query, ctx: &Context<'_>) -> String {
    match query {
        Query::Bool(query) => filtering_bool(query, ctx),
        Query::ConstantScore { filter, .. } => filtering(filter, ctx),
        Query::FunctionScore(query) if query.min_score.is_none() => filtering(&query.query, ctx),
        Query::Boosting(query) => filtering(&query.positive, ctx),
        Query::QueryString(_) => match &*expanded(query, ctx) {
            Query::QueryString(_) => of_leaf(query, ctx),
            expanded => filtering(expanded, ctx),
        },
        Query::RankFeature(query) => query.term(ctx.mappings),
        _ => {
            let shown = of_leaf(query, ctx);
            let inner = shown
                .strip_prefix("ConstantScore(")
                .and_then(|inner| inner.strip_suffix(')'));
            inner.map_or(shown.clone(), str::to_owned)
        }
    }
}

/// `query` as Lucene shows it, without its boost.
fn of_leaf(query: &Query, ctx: &Context<'_>) -> String {
    let shown = shown(query, ctx);
    unboosted(&shown).map_or(shown.clone(), |(query, _)| query.to_owned())
}

/// `query` as Lucene shows it once it has rewritten it: a range of keywords then scores a constant in its column too.
fn shown(query: &Query, ctx: &Context<'_>) -> String {
    let shown = original(describe(query, ctx.mappings));
    if let Query::Range(range) = query
        && let Some(FieldType::Keyword) = fields::lookup(ctx.mappings, &range.field)
        && let Some((index, column)) = shown.split_once(", dvQuery=")
        && let Some((column, rest)) = column.rsplit_once(']')
    {
        return format!("{index}, dvQuery=ConstantScore({column}]){rest}");
    }
    shown
}

/// Every document.
pub fn every() -> Compiled {
    Box::new(Told {
        query: Box::new(ConstScoreQuery::new(Box::new(AllQuery), 0.0)),
        name: Some(EVERY.to_owned()),
        filter: EVERY.to_owned(),
        whole: None,
    })
}

/// [`filtering`] inside another query, where several clauses are in parentheses.
fn within(query: &Query, ctx: &Context<'_>) -> String {
    let shown = filtering(query, ctx);
    if is_boolean(query, ctx.mappings) && shown.contains(' ') && !shown.starts_with('(') {
        format!("({shown})")
    } else {
        shown
    }
}

fn filtering_bool(query: &Bool, ctx: &Context<'_>) -> String {
    let all = |clauses: &[Query]| -> Vec<String> {
        let clauses = clauses.iter();
        clauses.map(|clause| within(clause, ctx)).collect()
    };
    let mut required = all(&query.must);
    required.extend(all(&query.filter));
    let minimum = query.minimum_should_match.as_deref();
    let minimum = minimum.map_or(0, |spec| minimum_should_match(spec, query.should.len()));
    joined(
        &required,
        &all(&query.must_not),
        &all(&query.should),
        minimum,
    )
}

/// What the compiled clause `query` is called where it only filters.
fn of_compiled(query: &Compiled) -> String {
    if let Some(told) = query.downcast_ref::<Told>() {
        return told.filter.clone();
    }
    if let Some(text) = query.downcast_ref::<TextQuery>() {
        return text.shown();
    }
    let Some(inner) = query.downcast_ref::<SumBool>() else {
        return String::new();
    };
    let all = |clauses: &[Compiled]| -> Vec<String> {
        let names = clauses.iter().map(|clause| {
            let name = of_compiled(clause);
            let text = clause.downcast_ref::<TextQuery>();
            let is_list = text.is_some_and(|text| text.clauses.len() > 1)
                || clause.downcast_ref::<SumBool>().is_some();
            if is_list && name.contains(' ') && !name.starts_with('(') {
                format!("({name})")
            } else {
                name
            }
        });
        names.collect()
    };
    let mut required = all(&inner.must);
    required.extend(all(&inner.filter));
    joined(
        &required,
        &all(&inner.must_not),
        &all(&inner.should),
        inner.minimum,
    )
}

/// The names of the clauses `filter` beside those of `must`: each once, without those that a `must` clause asks for too
/// and those that every document matches, unless nothing else is required.
pub fn filters(must: &[Compiled], filter: &[Compiled]) -> Vec<String> {
    let musts: HashSet<String> = must.iter().map(of_compiled).collect();
    let mut seen = HashSet::new();
    let mut names: Vec<String> = filter.iter().map(of_compiled).collect();
    names.retain(|name| !name.is_empty() && !musts.contains(name) && seen.insert(name.clone()));
    if !must.is_empty() || names.iter().any(|name| name != EVERY) {
        names.retain(|name| name != EVERY);
    }
    names
}

/// A `bool` of clauses with these names, whose score nobody reads.
pub fn joined(required: &[String], not: &[String], should: &[String], minimum: usize) -> String {
    // What only scores is dropped.
    let should = if minimum == 0 && !required.is_empty() {
        &[]
    } else {
        should
    };
    if let ([only], [], []) | ([], [], [only]) = (required, not, should) {
        return only.clone();
    }
    let not = not.iter().map(|name| format!("-{name}"));
    let mut shown: Vec<String> = not.chain(should.iter().cloned()).collect();
    shown.extend(required.iter().map(|name| format!("#{name}")));
    if required.is_empty() && should.is_empty() {
        shown.push(format!("#{EVERY}"));
    }
    let shown = shown.join(" ");
    if minimum > 1 {
        format!("({shown})~{minimum}")
    } else {
        shown
    }
}

/// Whether `explanation` is that of a clause that matches every document.
pub fn is_every(explanation: &Explanation) -> bool {
    let name = &tree(explanation)["description"];
    name.as_str().is_some_and(|name| name.starts_with(EVERY))
}

/// A constant score for what matches `name`.
pub fn constant(name: &str, score: Score) -> Explanation {
    let name = format!("ConstantScore({name})");
    Explanation::new_with_string(executed(&boosted(name, score)), score)
}

/// A clause called `name` that a document must match and does.
pub fn required(name: String) -> Explanation {
    let mut matched = Explanation::new(REQUIRED, 0.0);
    matched.add_const("# clause", 0.0);
    matched.add_detail(Explanation::new_with_string(name, 1.0));
    matched
}

impl Clone for Told {
    fn clone(&self) -> Self {
        Self {
            query: self.query.box_clone(),
            name: self.name.clone(),
            filter: self.filter.clone(),
            whole: self.whole.clone(),
        }
    }
}

impl TantivyQuery for Told {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(ToldWeight {
            weight: self.query.weight(scoring)?,
            name: self.name.clone(),
            whole: self.whole.clone(),
        }))
    }
}

struct ToldWeight {
    weight: Box<dyn Weight>,
    name: Option<String>,
    whole: Option<Explanation>,
}

impl Weight for ToldWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        self.weight.scorer(reader, boost)
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let explanation = self.weight.explain(reader, doc)?;
        if let Some(whole) = &self.whole {
            return Ok(whole.clone());
        }
        Ok(match &self.name {
            Some(name) if is_leaf(&explanation) => {
                Explanation::new_with_string(name.clone(), explanation.value())
            }
            _ => explanation,
        })
    }
}

/// Whether `explanation` has no parts.
fn is_leaf(explanation: &Explanation) -> bool {
    tree(explanation)["details"]
        .as_array()
        .is_none_or(Vec::is_empty)
}
