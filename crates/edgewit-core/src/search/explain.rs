//! `_explain` (ADR 0045): whether one document matches a query, and how its score is computed, as Lucene's
//! explanation tree.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/explain/>

use num_traits::AsPrimitive;
use serde_json::{Map, Value, json};
use tantivy::{
    DocAddress, DocId, DocSet, SegmentReader, TERMINATED, Term,
    query::{EnableScoring, Explanation},
    schema::IndexRecordOption,
};

use super::{
    Filters, aliased,
    bm25::f32_of,
    clauses,
    column::Columns,
    combined_fields, compile,
    describe::{self, describe, expanded},
    filtered,
    full_text::{Match, MatchPhrase, Operator},
    hybrid::Hybrid,
    match_none::REASON,
    nested::Nesting,
    now,
    phrase_prefix::PhrasePrefix,
    query::Query,
    related::Related,
    sort::score_value,
};
use crate::{
    catalog::IndexMeta,
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings},
    shard::Shard,
    similarity, stop,
};

/// What Lucene says of a document that has the words of a phrase, but not side by side.
const NO_PHRASE: &str = "no matching phrase";

/// Document `id` of `shard` against `query` (through `meta`'s alias filter): `None` when the document is not
/// there, else whether it matches and the explanation.
///
/// # Errors
///
/// When the query does not build on the index, or the shard cannot be read.
pub fn explain(
    meta: &IndexMeta,
    shard: &Shard,
    query: &Query,
    filters: &Filters,
    id: &str,
) -> Result<Option<(bool, Value)>, IndexError> {
    let query = &*filtered(query, filters, &meta.name);
    found((meta, shard), query, id, |ctx, address| {
        at(ctx, query, address)
    })
}

/// [`explain`] for a `hybrid`: what each of its queries says.
///
/// # Errors
///
/// Those of [`explain`].
pub fn hybrid(
    meta: &IndexMeta,
    shard: &Shard,
    hybrid: &Hybrid,
    filters: &Filters,
    id: &str,
) -> Result<Option<(bool, Value)>, IndexError> {
    let union = hybrid.union();
    if filters.get(&meta.name).is_some() {
        return explain(meta, shard, &union, filters, id);
    }
    found((meta, shard), &union, id, |ctx, address| {
        each(ctx, &hybrid.queries, address)
    })
}

/// What `explained` says of document `id`, which `query` is for; `None` when it is not there.
fn found(
    (meta, shard): (&IndexMeta, &Shard),
    query: &Query,
    id: &str,
    explained: impl Fn(&compile::Context<'_>, DocAddress) -> Result<(bool, Value), IndexError>,
) -> Result<Option<(bool, Value)>, IndexError> {
    let searcher = shard.searcher();
    let one = [Query::Ids {
        values: vec![id.to_owned()],
        boost: 1.0,
    }];
    let ctx = compile::Context {
        nesting: Nesting::default().within(&one),
        ..compile::Context::of((meta, shard), &searcher, now())
    };
    // A query that does not build is refused, whether the document is there or not.
    clauses::compile(query, &ctx)?;
    let Some(address) = find(&searcher, &Term::from_field_text(ctx.schema.id, id)).map_err(io)?
    else {
        return Ok(None);
    };
    explained(&ctx, address).map(Some)
}

/// What the explanation of a `hybrid` is called.
pub(super) const COMBINED: &str = "combined score of:";

/// Whether the document at `address` matches any of `queries`, those of a `hybrid`, and what each says.
///
/// # Errors
///
/// Those of the queries.
pub fn each(
    ctx: &compile::Context<'_>,
    queries: &[Query],
    address: DocAddress,
) -> Result<(bool, Value), IndexError> {
    let all = queries.iter().map(|query| at(ctx, query, address));
    let (matches, details): (Vec<bool>, Vec<Value>) =
        all.collect::<Result<Vec<_>, _>>()?.into_iter().unzip();
    let scores = details.iter().filter_map(|detail| detail["value"].as_f64());
    let matches = matches.contains(&true);
    let shown = json!({
        // OpenSearch has a `float` in a `double` here.
        "value": f64::from(f32_of(scores.fold(0.0, f64::max))),
        "description": if matches { COMBINED } else { "no matching clause" },
        "details": details,
    });
    Ok((matches, shown))
}

/// Whether the document at `address` matches `query` on the shard of `ctx`, and why.
///
/// # Errors
///
/// Those of the query.
pub fn at(
    ctx: &compile::Context<'_>,
    query: &Query,
    address: DocAddress,
) -> Result<(bool, Value), IndexError> {
    let (searcher, mappings) = (ctx.searcher, ctx.mappings);
    let query = &*aliased::query(query, mappings, Some(ctx.names));
    let compiled = clauses::compile(query, ctx)?;
    let weight = compiled
        .weight(EnableScoring::enabled_from_searcher(searcher))
        .map_err(io)?;
    let query = &*expanded(query, ctx);
    let reader = searcher.segment_reader(address.segment_ord);
    let doc = address.doc_id;
    let explained = weight.explain(reader, doc);
    // It matches, but its score cannot be told.
    stop::check()?;
    Ok(match explained {
        Ok(explanation) => (true, shown(query, mappings, tree(&explanation))),
        Err(_) => (
            false,
            json!({
                "value": 0.0,
                "description": match query {
                    Query::MatchNone => REASON.to_owned(),
                    Query::Related(related) => unrelated(related, ctx, reader, doc)?,
                    Query::Intervals(_) => "no matching intervals".to_owned(),
                    Query::Span(_) => "no matching term".to_owned(),
                    Query::CombinedFields(query) if combined_fields::is_one_word(mappings, query) => {
                        "no matching term".to_owned()
                    }
                    Query::MatchPhrase(MatchPhrase { field, query, analyzer, .. })
                        if has_words(ctx, (reader, doc), &words(field, query, analyzer.as_ref(), false))? =>
                    {
                        NO_PHRASE.to_owned()
                    }
                    Query::PhrasePrefix(PhrasePrefix { field, query, analyzer, .. })
                        if has_words(
                            ctx,
                            (reader, doc),
                            &words(field, &query.as_str().into(), analyzer.as_ref(), true),
                        )? =>
                    {
                        NO_PHRASE.to_owned()
                    }
                    _ => unmatched(query, mappings, doc),
                },
                "details": [],
            }),
        ),
    })
}

/// Why Lucene says that `doc` is none of those that `related` finds.
fn unrelated(
    related: &Related,
    ctx: &compile::Context<'_>,
    reader: &SegmentReader,
    doc: DocId,
) -> Result<String, IndexError> {
    let join = ctx.mappings.join();
    let ids = join.and_then(|join| Some(join.ids(related.parent(&join)?)));
    let id = match ids {
        Some(ids) => Columns::open(reader, &ids).map_err(io)?.texts(doc).pop(),
        None => None,
    };
    Ok(id.map_or_else(
        || "Not a match".to_owned(),
        |id| format!("Not a match, join value {id}"),
    ))
}

fn io(err: tantivy::TantivyError) -> IndexError {
    IndexError::from(std::io::Error::other(err))
}

/// A leaf's description as Lucene's query shows it, where Edgewit's own scorer has no details to give: a `bool` of
/// one `filter` clause is that clause, scoring 0.
fn shown(query: &Query, mappings: &Mappings, mut tree: Value) -> Value {
    let inner = match query {
        Query::FunctionScore(query) => Some(&query.query),
        Query::ScriptScore(query) if query.is_painless() => Some(&query.query),
        _ => None,
    };
    if let Some(inner) = inner {
        let inner = executed(&describe(inner, mappings));
        name_constants(&mut tree, &inner);
        return tree;
    }
    let details = tree["details"].as_array();
    // Lucene shows nothing for a `knn`, so what found it is said.
    // And for a query of related documents, the id they share; for a `percolate`, its name.
    if matches!(
        query,
        Query::Knn(_) | Query::Related(_) | Query::Percolate(_)
    ) || details.is_some_and(|details| !details.is_empty())
    {
        return tree;
    }
    tree["description"] = match query {
        Query::Bool(inner)
            if inner.must.is_empty() && inner.should.is_empty() && inner.must_not.is_empty() =>
        {
            match inner.filter.as_slice() {
                [only] => format!("{}^0.0", executed(&describe(only, mappings))).into(),
                _ => executed(&describe(query, mappings)).into(),
            }
        }
        _ => executed(&describe(query, mappings)).into(),
    };
    tree
}

/// What tantivy calls it.
const CONSTANT: &str = "Const";

/// Calls what gives every document the same score `name`, wherever `tree` shows it.
fn name_constants(tree: &mut Value, name: &str) {
    if tree["description"] == CONSTANT {
        tree["description"] = name.into();
    }
    for detail in tree["details"].as_array_mut().into_iter().flatten() {
        name_constants(detail, name);
    }
}

/// The words of a phrase, wherever they stand.
fn words(field: &str, text: &Value, analyzer: Option<&String>, last_is_prefix: bool) -> Match {
    Match {
        operator: Operator::And,
        analyzer: analyzer.cloned(),
        last_is_prefix,
        ..Match::new(field, text.clone())
    }
}

/// Whether the document has all `words` in a field that is scored.
fn has_words(
    ctx: &compile::Context<'_>,
    (reader, doc): (&SegmentReader, DocId),
    words: &Match,
) -> Result<bool, IndexError> {
    if !is_scored(ctx.mappings, &words.field) {
        return Ok(false);
    }
    let compiled = compile::compile(&Query::Match(words.clone()), ctx)?;
    let weight = compiled.weight(EnableScoring::disabled_from_searcher(ctx.searcher));
    let mut scorer = weight
        .and_then(|weight| weight.scorer(reader, 1.0))
        .map_err(io)?;
    Ok(scorer.doc() <= doc && scorer.seek(doc) == doc)
}

/// Whether the field at `path` is a `text` whose words are scored.
fn is_scored(mappings: &Mappings, path: &str) -> bool {
    matches!(fields::lookup(mappings, path), Some(FieldType::Text(text)) if !text.match_only)
}

/// Why Lucene says that `doc` does not match `query`: the reason that nothing would, if there is one.
fn unmatched(query: &Query, mappings: &Mappings, doc: DocId) -> String {
    let shown = describe(query, mappings);
    let shown = executed(unboosted(&shown).map_or(&*shown, |(query, _)| query));
    let reason = shown.strip_prefix("MatchNoDocsQuery(\"");
    if let Some(reason) = reason.and_then(|reason| reason.strip_suffix("\")")) {
        return reason.to_owned();
    }
    let is_one_word = !shown.contains([' ', '*', '~', '"']);
    match query {
        Query::FunctionScore(query) => unmatched(&query.query, mappings, doc),
        Query::Boosting(query) => unmatched(&query.positive, mappings, doc),
        Query::Blended(_) => "No matching clause".to_owned(),
        Query::DisMax { queries, .. } => match queries.as_slice() {
            [only] => unmatched(only, mappings, doc),
            _ => "No matching clause".to_owned(),
        },
        Query::MultiMatch(query) => describe::only(mappings, query).map_or_else(
            || "No matching clause".to_owned(),
            |only| unmatched(&only, mappings, doc),
        ),
        Query::MatchPhrase(MatchPhrase { field, .. })
        | Query::PhrasePrefix(PhrasePrefix { field, .. })
            if is_scored(mappings, field) && shown.contains(":\"") =>
        {
            "no matching terms".to_owned()
        }
        Query::Term { field, .. }
        | Query::Match(Match { field, .. })
        | Query::MatchPhrase(MatchPhrase { field, .. })
            if is_scored(mappings, field) && is_one_word =>
        {
            "no matching term".to_owned()
        }
        _ => format!("{shown} doesn't match id {doc}"),
    }
}

/// The part of a query, `shown` as [`describe`] does, that looks at a single document: the approximation of a query that
/// has one, and the doc values of one that can use them. A boost stands behind it without parentheses.
fn executed(shown: &str) -> String {
    if let Some((query, boost)) = unboosted(shown) {
        return format!("{}^{boost}", executed(query));
    }
    let part = |wrapper: &str, last: &str| {
        let (_, part) = shown.strip_prefix(wrapper)?.rsplit_once(last)?;
        part.strip_suffix(')')
    };
    match part("ApproximateScoreQuery(", ", approximationQuery=") {
        Some("Approximate(*:*)") => "*:*".to_owned(),
        Some(approximation) => approximation.to_owned(),
        None => part("IndexOrDocValuesQuery(", ", dvQuery=")
            .unwrap_or(shown)
            .to_owned(),
    }
}

/// The query and the boost of `(query)^boost`.
fn unboosted(shown: &str) -> Option<(&str, &str)> {
    let (query, boost) = shown.strip_prefix('(')?.rsplit_once(")^")?;
    (is_closed(query) && !boost.contains(')')).then_some((query, boost))
}

/// Whether every parenthesis that closes in `text` opened in it.
fn is_closed(text: &str) -> bool {
    let mut open = 0_usize;
    text.chars().all(|symbol| match symbol {
        '(' => {
            open += 1;
            true
        }
        ')' if open == 0 => false,
        ')' => {
            open -= 1;
            true
        }
        _ => true,
    })
}

/// The live document holding `term`.
fn find(searcher: &tantivy::Searcher, term: &Term) -> tantivy::Result<Option<DocAddress>> {
    for (ord, reader) in searcher.segment_readers().iter().enumerate() {
        let index = reader.inverted_index(term.field())?;
        let Some(mut postings) = index.read_postings(term, IndexRecordOption::Basic)? else {
            continue;
        };
        let mut doc = postings.doc();
        while doc != TERMINATED {
            if reader
                .alive_bitset()
                .is_none_or(|alive| alive.is_alive(doc))
            {
                let ord = u32::try_from(ord).unwrap_or(u32::MAX);
                return Ok(Some(DocAddress::new(ord, doc)));
            }
            doc = postings.advance();
        }
    }
    Ok(None)
}

/// An explanation as `_explain` shows it: `value`, `description` and `details`, document counts as whole numbers.
#[must_use]
pub fn tree(explanation: &Explanation) -> Value {
    let Ok(Value::Object(fields)) = serde_json::to_value(explanation) else {
        return Value::Null;
    };
    node(fields)
}

fn node(mut fields: Map<String, Value>) -> Value {
    let mut description = fields.remove("description").unwrap_or_default();
    let mut value = fields.remove("value").unwrap_or_default();
    if let Some((count, what)) = description.as_str().and_then(similarity::counted) {
        value = count.into();
        description = what.into();
    } else if let Some(number) = value.as_f64() {
        value = score_value(number.as_());
    }
    let mut details: Vec<Value> = match fields.remove("details") {
        Some(Value::Array(details)) => details
            .into_iter()
            .map(|detail| match detail {
                Value::Object(fields) => node(fields),
                other => other,
            })
            .collect(),
        _ => Vec::new(),
    };
    let boost = description.as_str().and_then(boosted::of);
    if let (Some(boost), [clause]) = (boost, details.as_mut_slice()) {
        let mut boosted = boosted::hand_down(clause.take(), boost);
        boosted["value"] = value;
        return boosted;
    }
    json!({"value": value, "description": description, "details": details})
}

pub(super) mod boosted;
#[cfg(test)]
mod tests;
