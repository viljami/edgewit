//! `_explain` (ADR 0045): whether one document matches a query, and how its score is computed, as Lucene's
//! explanation tree.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/explain/>

use num_traits::AsPrimitive;
use serde_json::{Map, Value, json};
use tantivy::{
    DocAddress, DocSet, TERMINATED, Term,
    query::{EnableScoring, Explanation},
    schema::IndexRecordOption,
};

use super::{
    Filters, aliased,
    bm25::f32_of,
    clauses, compile,
    describe::{describe, expanded},
    filtered,
    hybrid::Hybrid,
    nested::Nesting,
    now,
    query::Query,
    sort::score_value,
};
use crate::{catalog::IndexMeta, error::IndexError, shard::Shard, similarity, stop};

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
    let ctx = &compile::Context {
        explained: Some(address),
        ..*ctx
    };
    let query = &*aliased::on(ctx, query);
    let compiled = clauses::compile(query, ctx)?;
    let weight = compiled
        .weight(EnableScoring::enabled_from_searcher(ctx.searcher))
        .map_err(io)?;
    let reader = ctx.searcher.segment_reader(address.segment_ord);
    let explained = weight.explain(reader, address.doc_id);
    // It matches, but its score cannot be told.
    stop::check()?;
    let Ok(explanation) = explained else {
        let query = &*expanded(query, ctx);
        return Ok((false, unmet::why(ctx, query, &compiled, address)?));
    };
    let mut tree = tree(&explanation);
    if let Query::Range(_) = query {
        // Alone, it need not find every document.
        let shown = describe(query, ctx.mappings);
        if shown.contains("Approximate(") {
            tree["description"] = executed(&shown).into();
        }
    }
    Ok((true, tree))
}

fn io(err: tantivy::TantivyError) -> IndexError {
    IndexError::from(std::io::Error::other(err))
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

/// `shown` with the query that each approximation stands for instead: inside another query Lucene runs that.
fn original(mut shown: String) -> String {
    const WRAPPER: &str = "ApproximateScoreQuery(originalQuery=";
    const LAST: &str = ", approximationQuery=Approximate(";
    while let Some(start) = shown.find(WRAPPER)
        && let Some(last) = shown[start..].find(LAST).map(|last| start + last)
        && let Some(end) = shown[last..].find("))").map(|end| last + end)
    {
        shown.replace_range(last..end + 2, "");
        shown.replace_range(start..start + WRAPPER.len(), "");
    }
    shown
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
        // What it says of itself has the boost already.
        let said = clause["description"].clone();
        let mut boosted = boosted::hand_down(clause.take(), boost);
        boosted["value"] = value;
        boosted["description"] = said;
        return boosted;
    }
    json!({"value": value, "description": description, "details": details})
}

pub(super) mod boosted;
#[cfg(test)]
mod tests;
pub(super) mod told;
mod unmet;
