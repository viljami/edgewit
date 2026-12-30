//! `inner_hits`: the objects that made a document a hit of a `nested` query, best first, found again for the
//! documents a response shows.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/inner-hits/>

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use tantivy::{DocAddress, DocId, Score};

use super::{Nested, Objects, address, is_mapped, levels, matches, objects};
use crate::{
    breaker,
    catalog::IndexMeta,
    error::IndexError,
    json_tree::{Kind, Node},
    painless::For,
    restrict,
    search::{
        Target, aliased, annotate,
        collect::{Hit, best},
        compile::Context,
        fetch_fields,
        highlight::Marker,
        named::Named,
        query::Query,
        related::Related,
        request::{self, SearchRequest, is_default},
        script_fields,
        scripted::{OnSegment, Scripted},
        sort::{Documents, SegmentKeys, SortField, pick, score_value},
    },
    suggest,
};

mod nameless;
mod related;

/// OpenSearch's default `size` for inner hits.
const DEFAULT_SIZE: i64 = 3;
/// The limit of [`named`] for a query whose shard has checked it.
const CHECKED: u64 = u64::MAX;
/// The keys of a search body that inner hits take.
const KEYS: &[&str] = &[
    "from",
    "size",
    "sort",
    "_source",
    "stored_fields",
    "script_fields",
    "highlight",
    "track_scores",
];
/// The key of [`InnerHits::of_bucket`].
pub const UNLIMITED: &str = "_unlimited";
/// Keys that OpenSearch takes and Edgewit does not, unless they ask for nothing.
const UNSUPPORTED: &[&str] = &["version", "seq_no_primary_term", "explain", "collapse"];

/// Which of the objects to show, and how.
#[derive(Debug, Clone, PartialEq)]
pub struct InnerHits {
    /// The path without one.
    name: Option<String>,
    request: SearchRequest,
    /// For any number of objects: those that the `top_hits` of a bucket looks through.
    is_unlimited: bool,
}

impl InnerHits {
    /// The best objects of a document as `request` asks for them, for a `top_hits`.
    #[must_use]
    pub fn of_bucket(name: &str, request: SearchRequest) -> Self {
        Self {
            name: Some(name.to_owned()),
            request,
            is_unlimited: true,
        }
    }

    /// Shows which of `queries`, the named ones of the `nested` query, match an object.
    pub fn name_queries(&mut self, queries: Vec<Named>) {
        self.request.named.add(queries);
    }
}

/// Parses `inner_hits`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown key, Edgewit's `illegal_argument_exception` for one it does
/// not support, and those of a search body for the others.
pub fn parse(node: &Node) -> Result<InnerHits, IndexError> {
    let mut name = None;
    let mut is_unlimited = false;
    let mut body = Vec::new();
    for field in node.fields().unwrap_or_default() {
        match field.name.as_str() {
            "name" => name = field.value.as_str().map(str::to_owned),
            // The query's own parameter decides.
            "ignore_unmapped" => {}
            // Edgewit's own, between the nodes of a cluster.
            UNLIMITED => is_unlimited = matches!(&field.value.kind, Kind::Bool(true)),
            "fields" | "docvalue_fields" => body.push(fetch_fields::of_object(field)?),
            key if KEYS.contains(&key) => body.push(field.clone()),
            key if UNSUPPORTED.contains(&key) => {
                if !matches!(&field.value.kind, Kind::Bool(false)) {
                    return Err(IndexError::illegal_argument(format!(
                        "[inner_hits] [{key}] is not supported by Edgewit"
                    )));
                }
            }
            _ => {
                return Err(suggest::unknown_field("inner_hits", field));
            }
        }
    }
    let size = body.iter().all(|field| field.name != "size");
    let body = Node {
        kind: Kind::Object(body),
        ..node.clone()
    };
    Ok(InnerHits {
        name,
        request: request::search(Some(&body), None, size.then_some(DEFAULT_SIZE))?,
        is_unlimited,
    })
}

/// A query with inner hits.
#[derive(Clone, Copy)]
pub enum Holder<'q> {
    Nested(&'q Nested),
    Related(&'q Related),
}

/// The queries with inner hits, by the name of these.
type Holders<'q> = BTreeMap<&'q str, (Holder<'q>, &'q InnerHits)>;

/// The queries in `query` whose inner hits show with its documents, by name. Those of a `must_not` never do.
/// `limit` is how many hits each may ask for.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a name used twice, or too many hits.
pub fn named(query: &Query, limit: u64) -> Result<Holders<'_>, IndexError> {
    let mut found = BTreeMap::new();
    name(query, limit, &mut found)?;
    Ok(found)
}

fn name<'q>(query: &'q Query, limit: u64, found: &mut Holders<'q>) -> Result<(), IndexError> {
    match query {
        Query::Bool(bool) => {
            let clauses = [&bool.filter, &bool.must, &bool.should];
            for clause in clauses.into_iter().flatten() {
                name(clause, limit, found)?;
            }
        }
        Query::ConstantScore { filter, .. } => name(filter, limit, found)?,
        Query::DisMax { queries, .. } => {
            for query in queries {
                name(query, limit, found)?;
            }
        }
        Query::Boosting(query) => {
            name(&query.positive, limit, found)?;
            name(&query.negative, limit, found)?;
        }
        Query::ScriptScore(query) => name(&query.query, limit, found)?,
        Query::Ltr(ltr) => {
            for query in ltr.queries() {
                name(query, limit, found)?;
            }
        }
        Query::FunctionScore(query) => name(&query.query, limit, found)?,
        Query::Nested(nested) => {
            let of = (&*nested.path, &*nested.query);
            if let Some(inner) = &nested.inner_hits {
                hold(Holder::Nested(nested), inner, of, limit, found)?;
            }
        }
        Query::Related(related) => {
            let of = (&*related.relation, &*related.query);
            if let Some(inner) = &related.inner_hits {
                hold(Holder::Related(related), inner, of, limit, found)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Adds `holder`, whose `inner` hits have the name of `field` when they have none, and checks those in its `query`.
fn hold<'q>(
    holder: Holder<'q>,
    inner: &'q InnerHits,
    (field, query): (&'q str, &'q Query),
    limit: u64,
    found: &mut Holders<'q>,
) -> Result<(), IndexError> {
    let window = inner.request.from.saturating_add(inner.request.size);
    if window > limit && !inner.is_unlimited {
        let name = inner.name.as_deref().unwrap_or("null");
        return Err(IndexError::illegal_argument(format!(
            "Inner result window is too large, the inner hit definition's [{name}]'s from + size must be less \
                     than or equal to: [{limit}] but was [{window}]. This limit can be set by changing the \
                     [index.max_inner_result_window] index level setting."
        )));
    }
    let name = inner.name.as_deref().unwrap_or(field);
    if found.insert(name, (holder, inner)).is_some() {
        return Err(IndexError::illegal_argument(format!(
            "[inner_hits] already contains an entry for key [{name}]"
        )));
    }
    named(query, limit)?;
    Ok(())
}

/// Adds the inner hits of `request` to `shown`, the documents at `hits` as a response shows them.
///
/// # Errors
///
/// Those of [`super::compile`], and of what the inner hits show.
pub fn add(
    targets: &[Target],
    request: &SearchRequest,
    hits: &[Hit],
    now: i64,
    shown: &mut [Value],
) -> Result<(), IndexError> {
    let query = &*request.hits_query();
    if hits.is_empty() || named(query, CHECKED)?.is_empty() {
        return Ok(());
    }
    for (target, (meta, shard)) in targets.iter().enumerate() {
        let of_target = || (0..).zip(hits).filter(|(_, hit)| hit.target == target);
        let mut places: Vec<(DocAddress, usize)> = of_target()
            .map(|(place, hit)| (hit.address, place))
            .collect();
        places.sort_unstable();
        let addresses: Vec<DocAddress> = places.iter().map(|(address, _)| *address).collect();
        let searcher = shard.searcher();
        let ctx = Context::of((meta, shard), &searcher, now);
        let inner = of(&ctx, meta, query, &addresses).map_err(|err| err.on_shard(&meta.name))?;
        for ((_, place), inner) in places.iter().zip(inner) {
            shown[*place]["inner_hits"] = inner.into();
        }
        for (address, place) in places {
            let more = related::of(&ctx, &targets[target], query, address)?;
            if let Some(inner) = shown[place]["inner_hits"].as_object_mut() {
                inner.extend(more);
            }
        }
    }
    if request.hit_meta.no_stored_fields {
        nameless::hide_ids(shown);
    }
    Ok(())
}

/// The inner hits of `query` in each of `parents`, which are in order.
fn of(
    ctx: &Context<'_>,
    meta: &IndexMeta,
    query: &Query,
    parents: &[DocAddress],
) -> Result<Vec<Map<String, Value>>, IndexError> {
    let query = &*aliased::query(query, ctx.mappings, Some(ctx.names));
    let mut all = vec![Map::new(); parents.len()];
    if parents.is_empty() {
        return Ok(all);
    }
    for (name, (holder, inner)) in named(query, CHECKED)? {
        let Holder::Nested(nested) = holder else {
            continue;
        };
        for shown in &mut all {
            shown.insert(name.to_owned(), response(&inner.request, &[], &[]));
        }
        if !is_mapped(ctx, nested)? {
            continue;
        }
        let read = objects::Reading {
            query: nested,
            scored: true,
            scripted: false,
            shown: Some(&inner.request),
        };
        objects::each(ctx, &read, Some(parents), &mut |ctx, objects| {
            let found = matches(ctx, &nested.query)?;
            for of_one in found.chunk_by(|a, b| objects.parent(a.0) == objects.parent(b.0)) {
                if let Ok(place) = parents.binary_search(&objects.parent(of_one[0].0)) {
                    let page = Page {
                        ctx,
                        meta,
                        nested,
                        request: &inner.request,
                        objects,
                    };
                    let shown = response(&inner.request, of_one, &page.show(of_one)?);
                    breaker::grew(breaker::size_of(&shown));
                    all[place].insert(name.to_owned(), shown);
                }
            }
            Ok(())
        })?;
    }
    Ok(all)
}

/// The object an `inner_hits` name stands for: `hits`, the page of the objects `found`.
fn response(request: &SearchRequest, found: &[(DocId, Score)], hits: &[Value]) -> Value {
    let best = found.iter().map(|(_, score)| *score).reduce(f32::max);
    json!({"hits": {
        "total": {"value": found.len(), "relation": "eq"},
        "max_score": max_score(request, best.map(score_value)),
        "hits": hits,
    }})
}

/// What OpenSearch shows as the best score of the inner hits that `request` asks for, when it is `best`.
fn max_score(request: &SearchRequest, best: Option<Value>) -> Option<Value> {
    let best = best.filter(|_| request.size > 0)?;
    if is_default(&request.sort) {
        return Some(best);
    }
    let has_scores = request.sort.iter().any(|spec| spec.field == "_score");
    request
        .track_scores
        .then(|| if has_scores { best } else { json!(0.0) })
}

/// The inner hits of one document.
struct Page<'a> {
    ctx: &'a Context<'a>,
    meta: &'a IndexMeta,
    nested: &'a Nested,
    request: &'a SearchRequest,
    objects: &'a Objects,
}

impl Page<'_> {
    /// The hits of the page among the objects `found`, as the response shows them.
    fn show(&self, found: &[(DocId, Score)]) -> Result<Vec<Value>, IndexError> {
        let (ctx, meta) = (self.ctx, self.meta);
        let io = |err: tantivy::TantivyError| IndexError::from(std::io::Error::other(err));
        let mut sort = self.request.sort.clone();
        if sort.is_empty() {
            sort.push(request::SortSpec::new("_score", true));
        }
        let fields = SortField::of_objects(&sort, ctx)?;
        let [segment, ..] = ctx.searcher.segment_readers() else {
            return Ok(Vec::new());
        };
        let objects: Vec<DocAddress> = found.iter().map(|&(object, _)| address(object)).collect();
        let fields = pick(ctx, &fields, Documents::These(&objects))?;
        let keys = SegmentKeys::open(&fields, segment, 0).map_err(io)?;
        let mut hits: Vec<Hit> = found
            .iter()
            .map(|&(object, score)| Hit {
                keys: keys.keys(&fields, object, object.into(), score, ctx.index),
                score,
                address: address(object),
                global: object.into(),
                target: 0,
                rescored: 0,
                group: None,
            })
            .collect();
        let size = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
        let from = size(self.request.from);
        best(
            &fields,
            &mut hits,
            from.saturating_add(size(self.request.size)),
        );
        hits.drain(..from.min(hits.len()));
        let mut parents: Vec<DocAddress> = hits.iter().map(|hit| hit.address).collect();
        parents.sort_unstable();
        let inner = of(ctx, meta, &self.nested.query, &parents)?;
        let matched = annotate::matched(ctx, &self.request.named, &parents)?;
        let wanted = self.request.highlight.as_ref();
        let marker = wanted.map(|wanted| Marker::of(wanted, &self.nested.query, meta));
        let scripts = self.request.script_fields.iter().map(|field| {
            let script = Scripted::on(ctx, &field.script, For::Field)?;
            Ok(script.on_documents(segment))
        });
        let scripts: Vec<OnSegment> = scripts.collect::<Result<_, IndexError>>()?;
        hits.iter()
            .map(|hit| {
                let mut shown = self.hit(hit, &fields, &scripts, marker.as_ref())?;
                let place = parents.binary_search(&hit.address).ok();
                if let Some(Some(matched)) = place.and_then(|place| matched.get(place)) {
                    shown.insert("matched_queries".to_owned(), matched.clone());
                }
                if let Some(inner) = place.and_then(|place| inner.get(place))
                    && !inner.is_empty()
                {
                    shown.insert("inner_hits".to_owned(), inner.clone().into());
                }
                Ok(shown.into())
            })
            .collect()
    }

    fn hit(
        &self,
        hit: &Hit,
        fields: &[SortField],
        scripts: &[OnSegment],
        marker: Option<&Marker<'_>>,
    ) -> Result<Map<String, Value>, IndexError> {
        let (request, meta) = (self.request, self.meta);
        let object = hit.address.doc_id;
        let mut out = Map::new();
        out.insert("_index".into(), meta.name.clone().into());
        out.insert("_id".into(), self.objects.id(object).into());
        out.insert("_nested".into(), self.place(object));
        let score = is_default(&request.sort).then(|| score_value(hit.score));
        out.insert("_score".into(), score.into());
        // As the document would show it with nothing else in it, which is what the paths of filters are for.
        let path = &self.nested.path;
        let alone = path.rsplit('.').fold(
            self.objects.value(object).clone(),
            |value, name| json!({ name: value }),
        );
        let whole = alone.to_string();
        let source = restrict::shown(meta, whole.as_bytes());
        let alone: Value = serde_json::from_slice(&source).unwrap_or_default();
        if request.source.enabled && meta.mappings.source.enabled {
            let filtered = match &alone {
                Value::Object(fields) if !request.source.is_identity() => {
                    request.source.apply(fields.clone()).into()
                }
                other => other.clone(),
            };
            let pointer = format!("/{}", path.replace('.', "/"));
            let object = filtered.pointer(&pointer).cloned();
            out.insert("_source".into(), object.unwrap_or_else(|| json!({})));
        }
        let mut shown =
            fetch_fields::of_hit((meta, self.objects.path()), ("", whole.as_bytes()), request)?;
        script_fields::add(&request.script_fields, scripts, hit.address, &mut shown)?;
        if !shown.is_empty() {
            out.insert("fields".into(), shown.into());
        }
        if let Some(marker) = marker {
            marker.mark((&alone, object), &mut out)?;
        }
        if !is_default(&request.sort) {
            let sort = fields.iter().zip(&hit.keys);
            out.insert(
                "sort".into(),
                sort.map(|(field, key)| field.render(key)).collect(),
            );
        }
        Ok(out)
    }

    /// The `_nested` of `object`: its field and place, and inside it those of the fields below.
    fn place(&self, object: DocId) -> Value {
        let path = &self.nested.path;
        let levels = levels(self.ctx.mappings, "", path);
        let mut at = "";
        let mut steps = Vec::new();
        for (level, offset) in levels.into_iter().zip(self.objects.offsets(object)) {
            steps.push((level[at.len()..].trim_start_matches('.'), offset));
            at = level;
        }
        steps
            .into_iter()
            .rev()
            .fold(Value::Null, |inside, (field, offset)| {
                let mut place = json!({"field": field, "offset": offset});
                if !inside.is_null() {
                    place["_nested"] = inside;
                }
                place
            })
    }
}
