//! `_search` and `_count` over one or more indices (spec §5, ADR 0008). Each shard of each index (ADR 0019) collects
//! its hits by the sort; they are merged across shards and indices, and paged with `from` and `size`. Search sees what the last
//! refresh committed (D6).

pub mod bm25;
pub mod boolean;
pub mod collapse;
pub mod collect;
pub mod column;
pub mod compile;
pub mod constant_score;
pub mod describe;
pub mod dis_max;
pub mod explain;
pub mod fetch_fields;
pub mod full_text;
pub mod fuzzy;
pub mod geo_query;
pub mod highlight;
pub mod hit_count;
pub mod limits;
pub mod lucene_regex;
pub mod multi_match;
pub mod nested;
pub mod partial;
pub mod phrase_prefix;
pub mod pinned;
pub mod query;
pub mod query_string;
pub mod request;
pub mod simple_query_string;
pub mod slice;
pub mod sloppy;
pub mod sort;
pub mod source;
pub mod term_pattern;
pub mod text;
pub mod validate;

use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Map, Value};
use tantivy::{TantivyDocument, collector::Count, schema::Value as _};

use self::{
    collect::{Collected, Hit, TopHits, best},
    compile::Context,
    query::Query,
    request::{MAX_RESULT_WINDOW, SearchRequest, SortSpec},
    sort::{Key, SortField, SortKind, score_value},
};
use crate::{
    aggs::{self, Reduction, state::State},
    catalog::IndexMeta,
    error::IndexError,
    shard::Shard,
};

/// The index and shard a search runs on.
pub type Target = (IndexMeta, Arc<Shard>);

/// The alias filters of a search, by index name (T-147): an index named here sees only what its filter matches.
pub type Filters = BTreeMap<String, Query>;

/// `query` as it runs on `index`: with the index's alias filter, if it has one, as a non-scoring clause.
#[must_use]
pub fn filtered<'a>(query: &'a Query, filters: &Filters, index: &str) -> Cow<'a, Query> {
    match filters.get(index) {
        Some(filter) => Cow::Owned(Query::Bool(query::Bool {
            must: vec![query.clone()],
            filter: vec![filter.clone()],
            boost: 1.0,
            ..query::Bool::default()
        })),
        None => Cow::Borrowed(query),
    }
}

/// A search's result, ready to render.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResult {
    /// Exact up to `track_total_hits`; `None` when the request asked for no total.
    pub total: Option<(u64, bool)>,
    pub max_score: Option<Value>,
    pub hits: Vec<Value>,
    pub shards: usize,
    /// The `aggregations` object, when the request asked for any.
    pub aggregations: Option<Map<String, Value>>,
}

/// Epoch milliseconds now, for date math.
#[must_use]
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Runs `request` on `targets`, sorted by index name.
///
/// # Errors
///
/// OpenSearch's `search_phase_execution_exception` wrapping a shard's failure: a value a field cannot hold, an
/// unmapped sort field, a result window over 10 000, or a `search_after` that does not fit the sort.
pub fn search(targets: &[Target], request: &SearchRequest) -> Result<SearchResult, IndexError> {
    pinned::holding(targets, || search_pinned(targets, request))
}

fn search_pinned(targets: &[Target], request: &SearchRequest) -> Result<SearchResult, IndexError> {
    if let Some(collapse) = &request.collapse {
        return collapse::search(targets, request, collapse);
    }
    let now = now();
    let window = request.from.saturating_add(request.size);
    let first = targets.first().map_or("", |(meta, _)| meta.name.as_str());
    let specs = sort_specs(first, request, window)?;
    let keep = usize::try_from(window).unwrap_or(usize::MAX);
    let field_sorted = !request.sort.is_empty() && !specs.iter().any(|spec| spec.field == "_score");
    let scoring = !field_sorted || request.track_scores;
    let mut hits = Vec::new();
    let mut total = 0;
    let mut max_score = None;
    let mut fields = Vec::new();
    // `top_hits` runs after the buckets are known (T-153); the engine gets the rest.
    let engine_aggs = request.aggs.as_deref().map(aggs::top_hits::strip);
    let mut aggregated = engine_aggs.as_deref().map(Reduction::new);
    let peers: Vec<tantivy::Searcher> = if request.dfs {
        targets.iter().map(|(_, shard)| shard.searcher()).collect()
    } else {
        Vec::new()
    };
    for (target, (meta, shard)) in targets.iter().enumerate() {
        fields = SortField::resolve(&specs, &meta.mappings, &meta.name, &meta.uuid)
            .map_err(|err| err.on_shard(&meta.name))?;
        let plan = Plan {
            fields: &fields,
            keep,
            scoring,
            now,
            target,
            place: target,
            peers: &peers,
        };
        let started = std::time::Instant::now();
        let shard_result = collect_target(meta, shard, request, engine_aggs.as_deref(), &plan);
        shard.counters.query(started.elapsed());
        let (collected, shard_aggs) = shard_result.map_err(|err| err.on_shard(&meta.name))?;
        if let (Some(reduction), Some((plans, states))) = (&mut aggregated, shard_aggs) {
            reduction.add(plans, states);
        }
        total += collected.total;
        max_score = match (max_score, collected.max_score) {
            (Some(a), Some(b)) => Some(f32::max(a, b)),
            (a, b) => a.or(b),
        };
        hits.extend(collected.hits);
    }
    best(&fields, &mut hits, keep);
    let page: Vec<Hit> = hits
        .into_iter()
        .skip(usize::try_from(request.from).unwrap_or(usize::MAX))
        .collect();
    let rendered = page
        .iter()
        .map(|hit| render_hit(targets, request, &fields, hit, field_sorted))
        .collect::<Result<Vec<_>, _>>()?;
    let total = request.track_total_hits.map(|limit| {
        if total > limit {
            (limit, false)
        } else {
            (total, true)
        }
    });
    let show_max = request.size > 0 && scoring;
    Ok(SearchResult {
        total,
        max_score: if show_max {
            max_score.map(score_value)
        } else {
            None
        },
        hits: rendered,
        shards: targets.len(),
        aggregations: finish(targets, request, aggregated)?,
    })
}

/// The sort of the request, `_score` descending when it has none, after checking the result window and
/// `search_after` as OpenSearch does.
fn sort_specs(
    first: &str,
    request: &SearchRequest,
    window: u64,
) -> Result<Vec<SortSpec>, IndexError> {
    if window > MAX_RESULT_WINDOW {
        return Err(IndexError::illegal_argument(format!(
            "Result window is too large, from + size must be less than or equal to: [{MAX_RESULT_WINDOW}] but was \
             [{window}]. See the scroll api for a more efficient way to request large data sets. This limit can be \
             set by changing the [index.max_result_window] index level setting."
        ))
        .on_shard(first));
    }
    let specs = if request.sort.is_empty() {
        if request.search_after.is_some() {
            return Err(
                IndexError::illegal_argument("Sort must contain at least one field.")
                    .on_shard(first),
            );
        }
        vec![SortSpec {
            field: "_score".to_owned(),
            descending: true,
            missing_first: false,
        }]
    } else {
        request.sort.clone()
    };
    if let Some(after) = &request.search_after
        && after.len() != specs.len()
    {
        return Err(IndexError::illegal_argument(format!(
            "search_after has {} value(s) but sort has {}.",
            after.len(),
            specs.len()
        ))
        .on_shard(first));
    }
    Ok(specs)
}

/// The `aggregations` object, with the `top_hits` that run after the buckets are known (T-153).
fn finish(
    targets: &[Target],
    request: &SearchRequest,
    aggregated: Option<Reduction<'_>>,
) -> Result<Option<Map<String, Value>>, IndexError> {
    let Some(mut rendered) = aggregated.map(Reduction::finish).transpose()? else {
        return Ok(None);
    };
    if let Some(aggs) = &request.aggs {
        aggs::top_hits::fill(targets, request, aggs, &mut rendered)?;
        aggs::meta::add(aggs, &mut rendered);
        let first = targets.first().map_or("", |(meta, _)| meta.name.as_str());
        aggs::composite::collapse(aggs, &mut rendered).map_err(|err| err.on_shard(first))?;
    }
    Ok(Some(rendered))
}

/// How one shard's hits are collected.
struct Plan<'a> {
    fields: &'a [SortField],
    keep: usize,
    scoring: bool,
    now: i64,
    target: usize,
    /// The shard's place for `_shard_doc` ([`collect::TopHits::place`]).
    place: usize,
    peers: &'a [tantivy::Searcher],
}

/// One shard's aggregation plans and states.
type ShardAggs = (Vec<aggs::plan::Plan>, Vec<State>);

/// One shard's matches: its count, best score and best hits, and its aggregations when the request has any.
fn collect_target(
    meta: &IndexMeta,
    shard: &Shard,
    request: &SearchRequest,
    aggs: Option<&[aggs::Agg]>,
    plan: &Plan<'_>,
) -> Result<(Collected, Option<ShardAggs>), IndexError> {
    let after = match &request.search_after {
        Some(values) => Some(Arc::new(
            plan.fields
                .iter()
                .zip(values)
                .map(|(field, value)| field.after(value))
                .collect::<Result<Vec<Key>, _>>()?,
        )),
        None => None,
    };
    let searcher = shard.searcher();
    let ctx = Context {
        mappings: &meta.mappings,
        searcher: &searcher,
        schema: shard.schema_fields(),
        now: plan.now,
        index: &meta.name,
        uuid: &meta.uuid,
        max_terms: meta.settings.max_terms(),
        peers: plan.peers,
    };
    let effective = filtered(&request.query, &request.filters, &meta.name);
    let query = compile::compile(&effective, &ctx)?;
    let place = (shard.number(), meta.settings.number_of_shards);
    let query = slice::restrict(query, request.slice.as_ref(), &ctx, place)?;
    let bases = shard.bases(&searcher)?;
    let io = |err: tantivy::TantivyError| IndexError::from(std::io::Error::other(err));
    let uncounted = hit_count::uncounted(&effective, &meta.mappings, &searcher);
    let collector = TopHits {
        fields: Arc::new(plan.fields.to_vec()),
        keep: plan.keep,
        after,
        scoring: plan.scoring,
        index: Arc::from(meta.name.as_str()),
        target: plan.target,
        place: plan.place,
        bases: Arc::new(bases),
        constant: boolean::constant_score(&*query),
        // Past `track_total_hits` (plus the matches the count leaves out) the total shows only a lower bound.
        count: request
            .track_total_hits
            .unwrap_or(0)
            .saturating_add(uncounted),
        counted: Arc::default(),
    };
    let Some(aggs) = aggs else {
        let mut collected = searcher.search(&*query, &collector).map_err(io)?;
        collected.total = collected.total.saturating_sub(uncounted);
        return Ok((collected, None));
    };
    let plans = aggs::plan::resolve(aggs, &meta.mappings)?;
    let aggregating = aggs::Aggregating::new(aggs, &plans);
    let mut collected = if plan.keep == 0 {
        // No hits to keep: the matches the aggregations collect anyway are the count.
        let every = matches!(*effective, Query::MatchAll { .. });
        let total = if every {
            searcher.search(&*query, &aggregating.clone().every())
        } else {
            searcher.search(&*query, &aggregating)
        }
        .map_err(io)?;
        Collected {
            total,
            ..Collected::default()
        }
    } else {
        searcher
            .search(&*query, &(collector, aggregating.clone()))
            .map_err(io)?
            .0
    };
    collected.total = collected.total.saturating_sub(uncounted);
    let states = aggregating.states();
    Ok((collected, Some((plans, states))))
}

fn render_hit(
    targets: &[Target],
    request: &SearchRequest,
    fields: &[SortField],
    hit: &Hit,
    field_sorted: bool,
) -> Result<Value, IndexError> {
    let (meta, shard) = &targets[hit.target];
    let searcher = shard.searcher();
    let schema = shard.schema_fields();
    let (id_field, source_field) = (schema.id, schema.source);
    let doc: TantivyDocument = searcher
        .doc(hit.address)
        .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
    let id = doc
        .get_first(id_field)
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let mut out = Map::new();
    out.insert("_index".into(), Value::String(meta.name.clone()));
    if !request.hit_meta.no_stored_fields {
        out.insert("_id".into(), Value::String(id.to_owned()));
    }
    let stored_number = |name: &str| {
        searcher
            .schema()
            .get_field(name)
            .ok()
            .and_then(|field| doc.get_first(field))
            .and_then(|value| value.as_u64())
    };
    if request.hit_meta.version {
        out.insert("_version".into(), stored_number("_version").into());
    }
    if request.hit_meta.seq_no_primary_term {
        out.insert("_seq_no".into(), stored_number("_seq_no").into());
        out.insert("_primary_term".into(), 1.into());
    }
    let scored = !field_sorted || request.track_scores;
    out.insert(
        "_score".into(),
        if scored {
            score_value(hit.score)
        } else {
            Value::Null
        },
    );
    let mut sources = doc
        .get_all(source_field)
        .filter_map(|value| value.as_bytes());
    let raw_source = sources.next().unwrap_or_default();
    // A custom routing is kept as a second `_source` value (ADR 0097).
    if let Some(routing) = sources.next() {
        out.insert(
            "_routing".into(),
            String::from_utf8_lossy(routing).into_owned().into(),
        );
    }
    let bytes = &*crate::restrict::source(meta, raw_source);
    if request.source.enabled {
        let source: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
        let source = match source {
            Value::Object(object) if !request.source.is_identity() => {
                Value::Object(request.source.apply(object))
            }
            other => other,
        };
        out.insert("_source".into(), source);
    }
    if !(request.fields.is_empty() && request.docvalue_fields.is_empty()) {
        let text = String::from_utf8_lossy(bytes);
        let shown = fetch_fields::render(
            &meta.mappings,
            &text,
            &request.fields,
            &request.docvalue_fields,
        )
        .map_err(|err| err.on_shard(&meta.name))?;
        if !shown.is_empty() {
            out.insert("fields".into(), Value::Object(shown));
        }
    }
    if let Some(marked) = request.highlight.as_ref().and_then(|wanted| {
        let source = serde_json::from_slice(bytes).unwrap_or(Value::Null);
        highlight::render(wanted, &highlight::terms::of(&request.query), &source)
    }) {
        out.insert("highlight".into(), Value::Object(marked));
    }
    if !(request.sort.is_empty() || fields.len() == 1 && fields[0].kind == SortKind::Score) {
        let sort = fields
            .iter()
            .zip(&hit.keys)
            .map(|(field, key)| field.render(key))
            .collect();
        out.insert("sort".into(), Value::Array(sort));
    }
    Ok(Value::Object(out))
}

/// Counts the documents `query` matches on `targets`.
///
/// # Errors
///
/// As [`search`] for a query a field cannot hold.
pub fn count(targets: &[Target], query: &Query) -> Result<u64, IndexError> {
    count_filtered(targets, query, &Filters::new())
}

/// Counts the documents `query` matches on `targets`, each through its alias filter (T-147).
///
/// # Errors
///
/// As [`search`] for a query a field cannot hold.
pub fn count_filtered(
    targets: &[Target],
    query: &Query,
    filters: &Filters,
) -> Result<u64, IndexError> {
    let now = now();
    let mut total = 0;
    for (meta, shard) in targets {
        let query = &*filtered(query, filters, &meta.name);
        let searcher = shard.searcher();
        let ctx = Context {
            mappings: &meta.mappings,
            searcher: &searcher,
            schema: shard.schema_fields(),
            now,
            index: &meta.name,
            uuid: &meta.uuid,
            max_terms: meta.settings.max_terms(),
            peers: &[],
        };
        let compiled = compile::compile(query, &ctx).map_err(|err| err.on_shard(&meta.name))?;
        let found = searcher
            .search(&*compiled, &Count)
            .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
        total += u64::try_from(found)
            .unwrap_or(u64::MAX)
            .saturating_sub(hit_count::uncounted(query, &meta.mappings, &searcher));
    }
    Ok(total)
}

#[cfg(test)]
mod tests;
