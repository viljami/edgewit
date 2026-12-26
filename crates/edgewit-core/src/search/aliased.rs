//! A search with the names of field aliases (ADR 0182) replaced by those of the fields they stand for, on one index:
//! what reads the index knows only the fields that are there.

use std::borrow::Cow;

use super::{
    compile::Context,
    covering::Needed,
    function_score::{FunctionScore, Rule},
    metadata::{self, Names},
    nested::candidates,
    outside,
    query::{Bool, Query},
};
use crate::{
    aggs::request::{Agg, AggKind, Source},
    catalog::IndexMeta,
    fields::INDEX,
    mapping::Mappings,
};

/// `query` on what `ctx` runs on.
pub fn on<'a>(ctx: &Context<'_>, query: &'a Query) -> Cow<'a, Query> {
    let on = if ctx.nesting.is_on_documents() {
        self::query
    } else {
        inside
    };
    on(query, ctx.mappings, Some(ctx.names))
}

/// `query` on the documents of an index with `mappings`, which finds nothing by the fields of their `nested` objects.
pub fn query<'a>(
    query: &'a Query,
    mappings: &Mappings,
    names: Option<Names<'_>>,
) -> Cow<'a, Query> {
    let mut query = inside(query, mappings, names);
    if mappings.all_fields().has_nested() {
        outside::mark(query.to_mut(), mappings);
    }
    query
}

/// `query` on the objects of a `nested` field, or on what may have them, in an index with `mappings`.
pub fn inside<'a>(
    query: &'a Query,
    mappings: &Mappings,
    names: Option<Names<'_>>,
) -> Cow<'a, Query> {
    let read = candidates::reads(query).unwrap_or_default();
    let is_known = |field: &&str| metadata::FIELDS.contains(field);
    let is_sparse = candidates::has(query, &|query| matches!(query, Query::Sparse(_)));
    let has_defaults = names.is_some_and(|names| names.default_fields().is_some());
    if !has_defaults
        && !is_sparse
        && !mappings.all_fields().has_aliases()
        && !read.iter().any(is_known)
    {
        return Cow::Borrowed(query);
    }
    let mut query = query.clone();
    rename(&mut query, mappings, names);
    Cow::Owned(query)
}

/// `aggs` on the index of `meta`. Their queries keep their names, which compiling them replaces.
pub fn aggs<'a>(aggs: &'a [Agg], meta: &IndexMeta) -> Cow<'a, [Agg]> {
    if !meta.mappings.has_aliases() && !aggs.iter().any(reads_index) {
        return Cow::Borrowed(aggs);
    }
    let mut aggs = aggs.to_vec();
    for agg in &mut aggs {
        rename_agg(agg, meta);
    }
    Cow::Owned(aggs)
}

fn rename_agg(agg: &mut Agg, meta: &IndexMeta) {
    rename_source(&mut agg.source, meta);
    match &mut agg.kind {
        AggKind::WeightedAvg(weight) => rename_source(weight, meta),
        AggKind::Composite(composite) => {
            for source in &mut composite.sources {
                rename_source(&mut source.source, meta);
            }
        }
        _ => {}
    }
    for sub in &mut agg.subs {
        rename_agg(sub, meta);
    }
}

fn rename_source(source: &mut Source, meta: &IndexMeta) {
    if let Some(field) = &mut source.field {
        rename_field(field, &meta.mappings);
        if field == INDEX {
            source.missing = Some(meta.name.as_str().into());
        }
    }
}

/// Whether `agg`, or one in it, reads `_index`. No column has it: it is the value of every document that is missing one.
fn reads_index(agg: &Agg) -> bool {
    let is_index = |source: &Source| source.field.as_deref() == Some(INDEX);
    sources(agg).into_iter().any(is_index) || agg.subs.iter().any(reads_index)
}

/// What `agg` reads, without those in it.
pub fn sources(agg: &Agg) -> Vec<&Source> {
    let mut sources = vec![&agg.source];
    match &agg.kind {
        AggKind::WeightedAvg(weight) => sources.push(weight),
        AggKind::Composite(composite) => {
            sources.extend(composite.sources.iter().map(|of| &of.source));
        }
        _ => {}
    }
    sources
}

fn rename_field(field: &mut String, mappings: &Mappings) {
    let target = mappings.target(field);
    if *target != **field {
        *field = target.into_owned();
    }
}

/// Replaces the aliases in `query`. A pattern, and the words of a `query_string`, may name them still: what expands those
/// gives the fields.
/// With `names`, a query on a metadata field becomes what it is on that index; one that cannot be asked stays, and fails
/// when it is compiled. One that names no field gets those that the index searches by default.
pub fn rename(query: &mut Query, mappings: &Mappings, names: Option<Names<'_>>) {
    if let Some(other) = replaced(query, mappings, names) {
        *query = other;
        return;
    }
    let defaults = || names?.default_fields();
    let field = match query {
        Query::Term { field, .. }
        | Query::Terms { field, .. }
        | Query::Exists { field, .. }
        | Query::Geo { field, .. } => field,
        Query::TermsSet(query) => {
            if let Needed::Field(field) = &mut query.needed {
                rename_field(field, mappings);
            }
            &mut query.field
        }
        Query::Range(query) => &mut query.field,
        Query::Shape(query) => &mut query.field,
        Query::RankFeature(query) => &mut query.field,
        Query::DistanceFeature(query) => &mut query.field,
        Query::Refused(query) => match &mut query.field {
            Some(field) => field,
            None => return,
        },
        Query::Percolate(query) => &mut query.field,
        Query::Match(query) => &mut query.field,
        Query::MatchPhrase(query) => &mut query.field,
        Query::PhrasePrefix(query) => &mut query.field,
        Query::Places(query) => &mut query.field,
        Query::Spans(query) => &mut query.field,
        Query::Span(query) => {
            let mut to_target = |field: &mut String| rename_field(field, mappings);
            return query.rule.each_field(&mut to_target);
        }
        Query::Intervals(query) => {
            query
                .rule
                .each_field(&mut |field| rename_field(field, mappings));
            &mut query.field
        }
        Query::TermPattern(query) => &mut query.field,
        Query::CombinedWord(query) => return rename_all(&mut query.fields, mappings),
        Query::Blended(query) => return rename_all(&mut query.fields, mappings),
        Query::Fuzzy(query) => return rename_all(&mut query.fields, mappings),
        Query::Bool(Bool {
            must,
            should,
            must_not,
            filter,
            ..
        }) => {
            let clauses = [must, should, must_not, filter].into_iter().flatten();
            return clauses.for_each(|clause| rename(clause, mappings, names));
        }
        Query::DisMax { queries, .. } => {
            return queries
                .iter_mut()
                .for_each(|query| rename(query, mappings, names));
        }
        Query::ConstantScore { filter, .. } => return rename(filter, mappings, names),
        Query::Knn(query) => {
            if let Some(filter) = &mut query.filter {
                rename(filter, mappings, names);
            }
            &mut query.field
        }
        Query::Nested(query) => return rename(&mut query.query, mappings, names),
        Query::Related(query) => return rename(&mut query.query, mappings, names),
        Query::ScriptScore(query) => return rename(&mut query.query, mappings, names),
        Query::AllFields(query) => return rename(query, mappings.all_fields(), names),
        Query::Boosting(query) => {
            rename(&mut query.positive, mappings, names);
            return rename(&mut query.negative, mappings, names);
        }
        Query::FunctionScore(query) => return rename_function_score(query, mappings, names),
        Query::MultiMatch(query) => {
            if query.fields.is_empty() {
                query.fields = defaults().unwrap_or_default();
            }
            return;
        }
        Query::QueryString(query) => {
            if query.fields.is_empty()
                && let Some(fields) = defaults()
            {
                query.fields = fields;
                query.listed = true;
            }
            return;
        }
        Query::Outside(query) => return rename(query, mappings, names),
        // Of these, the ones with fields find those behind the aliases themselves.
        Query::CombinedFields(_)
        | Query::MoreLikeThis(_)
        | Query::MatchAll { .. }
        | Query::MatchNone
        | Query::Ids { .. }
        | Query::ParentId(_)
        | Query::Sparse(_) => return,
    };
    rename_field(field, mappings);
}

/// The query that stands for `query` on an index: that of a metadata field, or the clauses of a `neural_sparse`.
fn replaced(query: &Query, mappings: &Mappings, names: Option<Names<'_>>) -> Option<Query> {
    if let Query::Sparse(sparse) = query {
        return Some(sparse.on(mappings));
    }
    metadata::rewritten(names?, query).ok()?
}

fn rename_function_score(query: &mut FunctionScore, mappings: &Mappings, names: Option<Names<'_>>) {
    rename(&mut query.query, mappings, names);
    for function in &mut query.functions {
        if let Some(filter) = &mut function.filter {
            rename(filter, mappings, names);
        }
        match &mut function.rule {
            Rule::FieldValue(rule) => rename_field(&mut rule.field, mappings),
            Rule::Decay(rule) => rename_field(&mut rule.field, mappings),
            Rule::Random(rule) => {
                if let Some(field) = &mut rule.field {
                    rename_field(field, mappings);
                }
            }
            Rule::One => {}
        }
    }
}

fn rename_all(fields: &mut [(String, f32)], mappings: &Mappings) {
    for (field, _) in fields {
        rename_field(field, mappings);
    }
}

#[cfg(test)]
mod tests;
