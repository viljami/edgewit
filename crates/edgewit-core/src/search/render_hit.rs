//! A hit as the response shows it: its metadata, `_source`, `fields`, `highlight` and `sort`.

use serde_json::{Map, Value};
use tantivy::{TantivyDocument, schema::Value as _};

use super::{
    Target,
    collapse::groups::Groups,
    collect::Hit,
    derived, fetch_fields,
    highlight::Markers,
    request::{SearchRequest, is_default},
    script_fields::OnHits,
    sort::{SortField, SortKind, hit_score},
};
use crate::{
    catalog::IndexMeta,
    error::IndexError,
    fields::{ID, INDEX, SEQ_NO},
    restrict,
    store::ignored,
};

/// Adds the value of the group of `hit` to its `fields`, when the request has a `collapse` and the document a value.
fn show_group(
    meta: &IndexMeta,
    request: &SearchRequest,
    hit: &Hit,
    out: &mut Map<String, Value>,
) -> Result<(), IndexError> {
    let (Some(collapse), Some(group)) = (&request.collapse, &hit.group) else {
        return Ok(());
    };
    let value = Groups::of(meta, collapse)?.shown(group);
    if value.is_null() {
        return Ok(());
    }
    let shown = out
        .entry("fields")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(shown) = shown {
        shown.insert(collapse.field.clone(), Value::Array(vec![value]));
    }
    Ok(())
}

/// The `_source` of a hit whose document is `bytes`, without what the mappings and the request leave out.
fn shown_source(
    meta: &IndexMeta,
    request: &SearchRequest,
    bytes: &[u8],
) -> Result<Option<Value>, IndexError> {
    if !request.source.enabled {
        return Ok(None);
    }
    if !meta.mappings.source.enabled {
        if request.source.is_identity() {
            return Ok(None);
        }
        let index = &meta.name;
        let why = format!(
            "unable to fetch fields from _source field: _source is disabled in the mappings for index [{index}]"
        );
        return Err(IndexError::illegal_argument(why).on_shard(index));
    }
    Ok(Some(match serde_json::from_slice(bytes) {
        Ok(Value::Object(object)) if !request.source.is_identity() => {
            Value::Object(request.source.apply(object))
        }
        other => other.unwrap_or_default(),
    }))
}

/// What the hits of a search are shown with, made once.
pub(super) struct Showing<'a> {
    markers: Markers<'a>,
    scripts: OnHits,
    derived: derived::shown::OnHits,
}

impl<'a> Showing<'a> {
    pub(super) fn of(request: &'a SearchRequest) -> Self {
        Self {
            markers: Markers::of(request),
            scripts: OnHits::default(),
            derived: derived::shown::OnHits::default(),
        }
    }
}

pub(super) fn render_hit<'a>(
    targets: &'a [Target],
    request: &SearchRequest,
    fields: &[SortField],
    hit: &Hit,
    field_sorted: bool,
    with: &mut Showing<'a>,
) -> Result<Value, IndexError> {
    let target = &targets[hit.target];
    let (meta, shard) = target;
    let searcher = shard.searcher();
    let schema = shard.schema_fields();
    let doc: TantivyDocument = searcher
        .doc(hit.address)
        .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
    let id = doc
        .get_first(schema.id)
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
        out.insert("_primary_term".into(), shard.primary_term().into());
    }
    let scored = !field_sorted || request.track_scores;
    let score = scored.then(|| hit_score(hit.score));
    out.insert("_score".into(), score.unwrap_or_default());
    if !request.hit_meta.no_stored_fields {
        let mut names = ignored::of(&searcher, hit.address)?;
        if let Some(rule) = &meta.shown_fields {
            names.retain(|name| rule.shows(name));
        }
        if !names.is_empty() {
            out.insert("_ignored".into(), names.into());
        }
    }
    let mut sources = doc
        .get_all(schema.source)
        .filter_map(|value| value.as_bytes());
    let raw_source = sources.next().unwrap_or_default();
    // A custom routing is kept as a second `_source` value (ADR 0097).
    let routing = sources
        .next()
        .filter(|_| !request.hit_meta.no_stored_fields);
    if let Some(routing) = routing {
        out.insert("_routing".into(), String::from_utf8_lossy(routing).into());
    }
    let bytes = restrict::shown(meta, raw_source);
    if let Some(source) = shown_source(meta, request, &bytes)? {
        out.insert("_source".into(), source);
    }
    let on_shard = |err: IndexError| err.on_shard(&meta.name);
    let mut shown =
        fetch_fields::of_hit((meta, ""), (id, raw_source), request).map_err(on_shard)?;
    if !request.docvalue_fields.is_empty() {
        let of_hit = [
            (ID, id.into()),
            (INDEX, meta.name.as_str().into()),
            (SEQ_NO, stored_number(SEQ_NO).into()),
        ];
        let metadata = fetch_fields::metadata(&request.docvalue_fields, &of_hit);
        shown.extend(metadata.map_err(on_shard)?);
    }
    with.derived
        .show(request, (hit.target, target), hit.address, &mut shown)
        .map_err(on_shard)?;
    with.scripts
        .add(request, (hit.target, target), hit.address, &mut shown)
        .map_err(on_shard)?;
    if !shown.is_empty() {
        out.insert("fields".into(), Value::Object(shown));
    }
    show_group(meta, request, hit, &mut out)?;
    if let Some(marker) = with.markers.on(hit.target, meta) {
        let whole = restrict::source(meta, raw_source);
        let source = serde_json::from_slice(&whole).unwrap_or_default();
        let mut source = meta.mappings.source.with_stored(source, &meta.mappings);
        with.derived
            .mark(request, (hit.target, target), hit.address, &mut source)
            .map_err(on_shard)?;
        let marked = marker.mark((&Value::Object(source), hit.address.doc_id), &mut out);
        marked.map_err(on_shard)?;
    }
    // OpenSearch leaves out the scores that a `collapse` sorts by, too.
    let is_collapsed_score =
        request.collapse.is_some() && matches!(fields, [only] if only.kind == SortKind::Score);
    if !(is_default(&request.sort) || is_collapsed_score) {
        let sort = fields
            .iter()
            .zip(&hit.keys)
            .map(|(field, key)| field.render(key))
            .collect();
        out.insert("sort".into(), Value::Array(sort));
    }
    Ok(Value::Object(out))
}
