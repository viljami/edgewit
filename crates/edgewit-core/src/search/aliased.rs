//! A search with the names of field aliases (ADR 0182) replaced by those of the fields they stand for, on one index:
//! what reads the index knows only the fields that are there.

use std::borrow::Cow;

use super::{
    function_score::Rule,
    query::{Bool, Query},
};
use crate::{
    aggs::request::{Agg, AggKind, Source},
    mapping::Mappings,
};

/// `query` on an index with `mappings`.
pub fn query<'a>(query: &'a Query, mappings: &Mappings) -> Cow<'a, Query> {
    if !mappings.all_fields().has_aliases() {
        return Cow::Borrowed(query);
    }
    let mut query = query.clone();
    rename(&mut query, mappings);
    Cow::Owned(query)
}

/// `aggs` on an index with `mappings`. Their queries keep their names, which compiling them replaces.
pub fn aggs<'a>(aggs: &'a [Agg], mappings: &Mappings) -> Cow<'a, [Agg]> {
    if !mappings.has_aliases() {
        return Cow::Borrowed(aggs);
    }
    let mut aggs = aggs.to_vec();
    for agg in &mut aggs {
        rename_agg(agg, mappings);
    }
    Cow::Owned(aggs)
}

fn rename_agg(agg: &mut Agg, mappings: &Mappings) {
    rename_source(&mut agg.source, mappings);
    match &mut agg.kind {
        AggKind::WeightedAvg(weight) => rename_source(weight, mappings),
        AggKind::Composite(composite) => {
            for source in &mut composite.sources {
                rename_source(&mut source.source, mappings);
            }
        }
        _ => {}
    }
    for sub in &mut agg.subs {
        rename_agg(sub, mappings);
    }
}

fn rename_source(source: &mut Source, mappings: &Mappings) {
    if let Some(field) = &mut source.field {
        rename_field(field, mappings);
    }
}

fn rename_field(field: &mut String, mappings: &Mappings) {
    let target = mappings.target(field);
    if *target != **field {
        *field = target.into_owned();
    }
}

/// Replaces the aliases in `query`. A pattern, and the words of a `query_string`, may name them still: what expands those
/// gives the fields.
pub fn rename(query: &mut Query, mappings: &Mappings) {
    let field = match query {
        Query::Term { field, .. }
        | Query::Terms { field, .. }
        | Query::Exists { field, .. }
        | Query::Geo { field, .. } => field,
        Query::Range(query) => &mut query.field,
        Query::Shape(query) => &mut query.field,
        Query::RankFeature(query) => &mut query.field,
        Query::Match(query) => &mut query.field,
        Query::MatchPhrase(query) => &mut query.field,
        Query::PhrasePrefix(query) => &mut query.field,
        Query::Places(query) => &mut query.field,
        Query::Spans(query) => &mut query.field,
        Query::TermPattern(query) => &mut query.field,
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
            return clauses.for_each(|clause| rename(clause, mappings));
        }
        Query::DisMax { queries, .. } => {
            return queries.iter_mut().for_each(|query| rename(query, mappings));
        }
        Query::ConstantScore { filter, .. } => return rename(filter, mappings),
        Query::Knn(query) => {
            if let Some(filter) = &mut query.filter {
                rename(filter, mappings);
            }
            &mut query.field
        }
        Query::Nested(query) => return rename(&mut query.query, mappings),
        Query::ScriptScore(query) => return rename(&mut query.query, mappings),
        Query::AllFields(query) => return rename(query, mappings.all_fields()),
        Query::Boosting(query) => {
            rename(&mut query.positive, mappings);
            return rename(&mut query.negative, mappings);
        }
        Query::FunctionScore(query) => {
            rename(&mut query.query, mappings);
            for function in &mut query.functions {
                if let Some(filter) = &mut function.filter {
                    rename(filter, mappings);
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
            return;
        }
        Query::MatchAll { .. }
        | Query::MatchNone
        | Query::Ids { .. }
        | Query::MultiMatch(_)
        | Query::QueryString(_) => return,
    };
    rename_field(field, mappings);
}

fn rename_all(fields: &mut [(String, f32)], mappings: &Mappings) {
    for (field, _) in fields {
        rename_field(field, mappings);
    }
}

#[cfg(test)]
mod tests;
