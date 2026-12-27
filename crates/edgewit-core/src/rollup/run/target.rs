//! The target of a rollup job: made for the job, or an index with the summaries of other jobs, whose mapping then
//! gets the job's fields. Its `_meta` names the jobs, so searches know what the documents hold after a job is gone.

use serde_json::{Map, Value, json};

use super::{Document, page, page::Reads};
use crate::{
    aggs::distinct::precision,
    bulk::{self, Action, Operation, Payload},
    catalog::IndexMeta,
    engine::{Engine, index_from},
    error::ErrorKind,
    fields,
    if_match::IfMatch,
    mapping::{FieldType, MappingUpdate},
    mustache::{Escape, Limits, Template},
    rollup::{Dimension, Job, Metric, target_settings},
};

/// `name` with its templates filled in from `ctx`.
///
/// # Errors
///
/// It is no template.
pub fn resolve(name: &str, ctx: &Value) -> Result<String, String> {
    Template::parse(name, Escape::Json)
        .and_then(|template| template.render(&json!({ "ctx": ctx }), Limits::SEARCH))
        .map_err(|why| why.reason)
}

/// Prepares the target of `job`, whose source starts with `source`, and tells the index that documents go to.
///
/// # Errors
///
/// The failure reason `_explain` reports.
pub fn prepare(
    engine: &Engine,
    job: &Job,
    source: &IndexMeta,
    reads: Reads,
) -> Result<String, String> {
    let name = resolve(
        &job.target_index,
        &json!({"source_index": job.source_index}),
    )?;
    let catalog = engine.catalog();
    let mappings = mappings(job, source, reads);
    let is_alias = catalog.is_alias(&name);
    if is_alias {
        check_alias(engine, job, &name)?;
    } else if !catalog.contains(&name) {
        return match create(engine, job, &name, &mappings) {
            Err(_) => Err(format!("Failed to create target index [{name}]")),
            Ok(()) => Ok(name),
        };
    }
    let index = catalog.write_index(&name).map_err(|err| err.reason)?;
    let meta = catalog.get(&index).ok_or("the target index is gone")?;
    if !is_alias && !meta.settings.rollup_index {
        return Err(format!("Target index [{index}] is a non rollup index"));
    }
    if meta.settings.rollup_index && knows(&meta, job) {
        return Ok(index);
    }
    let failed = || format!("Failed to update mappings of target index [{index}] with rollup job");
    let update = MappingUpdate::parse(&with_job(mappings, Some(&meta), job));
    let update = update.map_err(|_| failed())?;
    let change = |meta: &mut IndexMeta| {
        meta.settings.rollup_index = true;
        meta.merge_mappings(&update)
    };
    let changed = catalog.update(std::slice::from_ref(&index), change);
    changed.map_err(|_| failed())?;
    Ok(index)
}

/// Refuses the alias `name` when an index behind it, other than the one that takes writes, holds more than `job`'s
/// documents.
fn check_alias(engine: &Engine, job: &Job, name: &str) -> Result<(), String> {
    let catalog = engine.catalog();
    let to = catalog.write_index(name).map_err(|err| err.reason)?;
    let behind = catalog.resolve(name).map_err(|err| err.reason)?;
    for index in behind.iter().filter(|index| **index != to) {
        let Some(meta) = catalog.get(index) else {
            continue;
        };
        let owners: Vec<&String> = owners(&meta).map(|(id, _)| id).collect();
        match owners.as_slice() {
            [one] if **one == job.id => {}
            [] | [_] => {
                let id = &job.id;
                return Err(format!(
                    "Backing index [{index}] has to have owner rollup job with id:[{id}]"
                ));
            }
            _ => {
                return Err(format!(
                    "Backing index [{index}] has multiple rollup job owners"
                ));
            }
        }
    }
    Ok(())
}

/// The jobs in the `_meta` of `index`, by their ids.
pub fn owners(index: &IndexMeta) -> impl Iterator<Item = (&String, &Value)> {
    let jobs = index.mappings.meta.as_ref();
    let jobs = jobs.and_then(|meta| meta.get("rollups")?.as_object());
    jobs.into_iter().flatten()
}

/// Whether the mapping of `index` has the fields of `job`.
fn knows(index: &IndexMeta, job: &Job) -> bool {
    let shown = job.render(None);
    let is_job = |kept: &Value| {
        kept["dimensions"] == shown["dimensions"] && kept["metrics"] == shown["metrics"]
    };
    owners(index).any(|(id, kept)| *id == job.id && is_job(kept))
}

fn create(engine: &Engine, job: &Job, name: &str, mappings: &Value) -> Result<(), String> {
    let mut body = json!({"mappings": with_job(mappings.clone(), None, job)});
    if let Some(settings) = &job.target_index_settings {
        body["settings"] = target_settings::render(settings);
    }
    let made = index_from(name, body.to_string().as_bytes());
    let mut meta = made.map_err(|err| err.reason)?;
    meta.settings.rollup_index = true;
    // Retention can then expire old summaries (#146): their age is the bucket's start.
    meta.settings.timestamp_field = job.dimensions.first().map(Dimension::path);
    engine.catalog().check_new(name).map_err(|err| err.reason)?;
    match engine.catalog().create(meta) {
        Err(err) if err.kind != ErrorKind::ResourceAlreadyExistsException => Err(err.reason),
        _ => Ok(()),
    }
}

/// `mappings` with a `_meta` that has `job` beside what `index` has there.
fn with_job(mut mappings: Value, index: Option<&IndexMeta>, job: &Job) -> Value {
    let kept = index.and_then(|index| index.mappings.meta.clone());
    let mut meta = kept.filter(Value::is_object).unwrap_or_else(|| json!({}));
    if !meta["rollups"].is_object() {
        meta["rollups"] = json!({});
    }
    meta["rollups"][&job.id] = job.render(None);
    mappings["_meta"] = meta;
    mappings
}

/// The fields that `job` writes.
fn mappings(job: &Job, source: &IndexMeta, reads: Reads) -> Value {
    let mut fields: Vec<(String, Value)> = Vec::new();
    let of_type = |kind: &str| json!({"type": kind});
    for dimension in &job.dimensions {
        let kind = match dimension {
            Dimension::DateHistogram { .. } => "date",
            Dimension::Histogram { .. } => "double",
            Dimension::Terms { .. } => term(fields::lookup(
                &source.mappings,
                &reads.dimension(dimension),
            )),
        };
        fields.push((dimension.path(), of_type(kind)));
    }
    for field in &job.metrics {
        for (metric, part) in field.parts() {
            let mapping = match metric {
                Metric::Cardinality {
                    precision_threshold,
                } => json!({"type": "hll", "precision": precision(precision_threshold)}),
                _ if part.ends_with("value_count") => of_type("long"),
                _ => of_type("double"),
            };
            fields.push((format!("{}.{part}", field.source_field), mapping));
        }
    }
    fields.push(("rollup._id".to_owned(), of_type("keyword")));
    fields.push((page::DOC_COUNT.to_owned(), of_type("long")));
    fields.push(("rollup._schema_version".to_owned(), of_type("long")));
    let mut properties = Map::new();
    for (path, mapping) in fields {
        insert(&mut properties, &path, mapping);
    }
    json!({ "properties": properties })
}

/// The type for the values of the field `source`.
fn term(source: Option<&FieldType>) -> &'static str {
    match source {
        Some(FieldType::Date(_) | FieldType::DateNanos(_)) => "date",
        Some(FieldType::Boolean) => "boolean",
        Some(FieldType::Long | FieldType::Integer | FieldType::Short | FieldType::Byte) => "long",
        Some(FieldType::UnsignedLong) => "unsigned_long",
        Some(
            FieldType::Double | FieldType::Float | FieldType::HalfFloat | FieldType::ScaledFloat(_),
        ) => "double",
        _ => "keyword",
    }
}

/// Maps the field at the dotted `path` as `mapping`, in objects made on the way.
fn insert(properties: &mut Map<String, Value>, path: &str, mapping: Value) {
    let Some((head, rest)) = path.split_once('.') else {
        properties.insert(path.to_owned(), mapping);
        return;
    };
    let object = properties
        .entry(head)
        .or_insert_with(|| json!({"properties": {}}));
    if let Some(inner) = object["properties"].as_object_mut() {
        insert(inner, rest, mapping);
    }
}

/// Writes `documents` to `index` and refreshes it.
///
/// # Errors
///
/// The first document's failure reason.
pub fn write(engine: &Engine, index: &str, documents: Vec<Document>) -> Result<(), String> {
    if documents.is_empty() {
        return Ok(());
    }
    if let Some(peers) = engine.peers() {
        return peers.index(index, documents);
    }
    let operations = documents
        .into_iter()
        .map(|document| Operation {
            action: Action::Index,
            index: index.to_owned(),
            id: Some(document.id),
            payload: Payload::Source(document.source.to_string()),
            pipeline: None,
            if_match: IfMatch::default(),
            routing: document.routing,
        })
        .collect();
    let items =
        bulk::execute(engine, operations, true, &|_, _| Ok(())).map_err(|err| err.reason)?;
    let mut failed = items.iter().filter_map(|item| item.result.as_ref().err());
    match failed.next() {
        Some(err) => Err(format!("indexing into [{index}] failed: {}", err.reason)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
