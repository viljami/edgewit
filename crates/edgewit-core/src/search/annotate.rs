//! What each hit says of the queries that found it: `matched_queries` with those that have a `_name`, and with
//! `explain` how its score came to be, the rescorers' part included. ADR 0158.
//! <https://docs.opensearch.org/3.10/query-dsl/#named-queries>

use serde_json::{Map, Value, json};
use tantivy::{DocAddress, Score, query::EnableScoring};

use super::{
    Target, clauses,
    collect::Hit,
    compile::Context,
    explain,
    hybrid::Hybrid,
    ltr::logging,
    named::{Named, NamedQueries},
    nested::Nesting,
    percolate,
    query::Query,
    request::{SearchRequest, flag},
    rescore::Rescore,
    sort::score_value,
};
use crate::{error::IndexError, java_hash, json_tree::Field, stop};

/// The `_node` of an explained hit.
pub const NODE: &str = "edgewit";

/// `explain`: the query whose scores to explain. The filters of an alias or a role are not part of it: they give no
/// score, and a role's is not for its users to read.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Explain {
    #[default]
    No,
    /// The request's own.
    Own,
    /// The one that the request was made from.
    Of(Box<Query>),
}

impl Explain {
    /// `explain` of a search body.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value that is no boolean.
    pub fn parse(field: &Field) -> Result<Self, IndexError> {
        Ok(if flag(field)? { Self::Own } else { Self::No })
    }

    /// The same for a request that asks for some documents of `base`.
    #[must_use]
    pub fn part_of(&self, base: &SearchRequest) -> Self {
        match self {
            Self::Own => Self::Of(Box::new(base.query.clone())),
            other => other.clone(),
        }
    }
}

/// Adds `matched_queries`, what `percolate` queries say, and `_explanation` to `shown`, the documents at `hits` as a
/// response shows them.
///
/// # Errors
///
/// Those of the queries.
pub fn add(
    targets: &[Target],
    request: &SearchRequest,
    hits: &[Hit],
    now: i64,
    shown: &mut [Value],
) -> Result<(), IndexError> {
    let base = &request.query;
    let percolates = percolate::shown::is_in(base);
    let is_plain = request.named.queries.is_empty() && request.logs.is_empty();
    if is_plain && request.explain == Explain::No && !percolates {
        return Ok(());
    }
    for (target, (meta, shard)) in targets.iter().enumerate() {
        let places: Vec<usize> = (0..hits.len())
            .filter(|place| hits[*place].target == target)
            .collect();
        if places.is_empty() {
            continue;
        }
        let searcher = shard.searcher();
        // A `nested` query has to look at the objects of the hits alone.
        let ids = places
            .iter()
            .filter_map(|place| shown[*place]["_id"].as_str());
        let ids = [Query::Ids {
            values: ids.map(str::to_owned).collect(),
            boost: 1.0,
        }];
        let nesting = if request.hit_meta.no_stored_fields {
            Nesting::default()
        } else {
            Nesting::default().within(&ids)
        };
        let ctx = Context {
            nesting,
            ..Context::of((meta, shard), &searcher, now)
        };
        let on_shard = |err: IndexError| err.on_shard(&meta.name);
        let addresses: Vec<DocAddress> = places.iter().map(|place| hits[*place].address).collect();
        let matched = matched(&ctx, &request.named, &addresses);
        for (place, matched) in places.iter().zip(matched.map_err(on_shard)?) {
            if let Some(matched) = matched {
                shown[*place]["matched_queries"] = matched;
            }
        }
        if !request.logs.is_empty() {
            let queries = (&*request.named.queries, &*request.rescore);
            let logs = logging::of(&ctx, &request.logs, queries, &addresses).map_err(on_shard)?;
            for (place, log) in places.iter().zip(logs) {
                shown[*place]["fields"][logging::SHOWN] = json!([log]);
            }
        }
        if percolates {
            let mut found: Vec<(DocAddress, &mut Value)> = shown
                .iter_mut()
                .zip(hits)
                .filter(|(_, hit)| hit.target == target)
                .map(|(shown, hit)| (hit.address, shown))
                .collect();
            percolate::shown::add(&ctx, base, request.highlight.as_ref(), &mut found)
                .map_err(on_shard)?;
        }
        let (query, hybrid) = match &request.explain {
            Explain::No => continue,
            Explain::Own => (&request.query, request.hybrid.as_deref()),
            Explain::Of(base) => (&**base, None),
        };
        let query = request
            .narrow
            .boosted(query, &meta.name)
            .map_err(on_shard)?;
        for place in places {
            stop::check()?;
            let explanation = explained(&ctx, (&query, hybrid), &request.rescore, &hits[place]);
            let hit = &mut shown[place];
            hit["_shard"] = format!("[{}][{}]", meta.name, shard.number()).into();
            hit["_node"] = NODE.into();
            hit["_explanation"] = explanation.map_err(on_shard)?;
        }
    }
    Ok(())
}

/// For each document at `addresses` the names of those of `named` that match it, with their scores when it asks for them;
/// `None` when none does.
///
/// # Errors
///
/// Those of the queries.
pub fn matched(
    ctx: &Context<'_>,
    named: &NamedQueries,
    addresses: &[DocAddress],
) -> Result<Vec<Option<Value>>, IndexError> {
    let mut all: Vec<Map<String, Value>> = vec![Map::new(); addresses.len()];
    let mut found: Vec<Vec<&str>> = vec![Vec::new(); addresses.len()];
    let scored = named.scored;
    let mut queries: Vec<&Named> = named.queries.iter().collect();
    java_hash::in_map_order(&mut queries, |named| &named.name);
    for Named { name, query } in queries {
        for (place, score) in scores(ctx, query, scored, addresses)? {
            found[place].push(name);
            all[place].insert(name.clone(), score_value(score));
        }
    }
    Ok(found
        .into_iter()
        .zip(all)
        .map(|(found, scores)| match found.as_slice() {
            [] => None,
            _ if scored => Some(scores.into()),
            _ => Some(json!(found)),
        })
        .collect())
}

/// Which of the documents at `addresses` match `query`, by their place, with their scores when `scored`.
fn scores(
    ctx: &Context<'_>,
    query: &Query,
    scoring: bool,
    addresses: &[DocAddress],
) -> Result<Vec<(usize, Score)>, IndexError> {
    let enabled = if scoring {
        EnableScoring::enabled_from_searcher(ctx.searcher)
    } else {
        EnableScoring::disabled_from_searcher(ctx.searcher)
    };
    let weight = clauses::compile(query, ctx)?.weight(enabled).map_err(io)?;
    let mut places: Vec<usize> = (0..addresses.len()).collect();
    places.sort_by_key(|place| addresses[*place]);
    let segment = |place: &usize| addresses[*place].segment_ord;
    let mut found = Vec::new();
    for places in places.chunk_by(|a, b| segment(a) == segment(b)) {
        stop::check()?;
        let reader = ctx.searcher.segment_reader(segment(&places[0]));
        let mut scorer = weight.scorer(reader, 1.0).map_err(io)?;
        for place in places {
            let doc = addresses[*place].doc_id;
            if scorer.doc() < doc {
                scorer.seek(doc);
            }
            if scorer.doc() == doc {
                found.push((*place, if scoring { scorer.score() } else { 1.0 }));
            }
        }
    }
    Ok(found)
}

/// How `hit` got its score from `query`, which may be that of a `hybrid`, and `rescores`.
fn explained(
    ctx: &Context<'_>,
    (query, hybrid): (&Query, Option<&Hybrid>),
    rescores: &[Rescore],
    hit: &Hit,
) -> Result<Value, IndexError> {
    let (_, mut shown) = match hybrid {
        Some(hybrid) => explain::each(ctx, &hybrid.queries, hit.address)?,
        None => explain::at(ctx, query, hit.address)?,
    };
    for (step, rescore) in rescores.iter().enumerate() {
        let first = product(&shown, rescore.query_weight, "primaryWeight");
        let second = if hit.rescored & 1_u32.unbounded_shl(u32::try_from(step).unwrap_or(32)) == 0 {
            None
        } else {
            Some(explain::at(ctx, &rescore.query, hit.address)?).filter(|(matches, _)| *matches)
        };
        shown = match second {
            None => first.1,
            Some((_, second)) => {
                let second = product(&second, rescore.rescore_query_weight, "secondaryWeight");
                json!({
                    "value": score_value(rescore.mode.join(first.0, second.0)),
                    "description": format!("{} of:", rescore.mode.name()),
                    "details": [first.1, second.1],
                })
            }
        };
    }
    Ok(shown)
}

/// The score that `explanation` explains times `weight`, and the explanation of that.
fn product(explanation: &Value, weight: f32, called: &str) -> (f32, Value) {
    let text = explanation["value"].to_string();
    let score = text.parse().unwrap_or(0.0_f32) * weight;
    let weight = json!({"value": score_value(weight), "description": called, "details": []});
    let shown = json!({
        "value": score_value(score),
        "description": "product of:",
        "details": [explanation, weight],
    });
    (score, shown)
}

fn io(err: tantivy::TantivyError) -> IndexError {
    IndexError::from(std::io::Error::other(err))
}

#[cfg(test)]
mod tests;
