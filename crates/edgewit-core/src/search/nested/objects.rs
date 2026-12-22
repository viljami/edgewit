//! The objects of a `nested` field as an index of their own, in memory: one document each, with the values the
//! mappings give it, so that any query runs on it as on a shard.

use std::sync::Arc;

use serde_json::Value;
use tantivy::{DocAddress, DocId, Searcher, TantivyDocument, schema::Value as _};

use super::{Nested, Nesting, candidates, is_under, levels};
use crate::{
    breaker::{self, Charge},
    error::IndexError,
    fields,
    mapping::Mappings,
    search::compile::Context,
    stop,
    store::memory::Memory,
};

/// How many objects are in memory at a time.
const BATCH: usize = 20_000;
/// The most documents of a shard whose objects are all read for the statistics that score text.
const WEIGHED_DOCS: u64 = 10_000;
/// The most objects read for that.
const WEIGHED_OBJECTS: usize = 100_000;

/// What to read the objects of a `nested` query for.
#[derive(Clone, Copy)]
pub struct Reading<'a> {
    pub query: &'a Nested,
    /// Whether their scores matter.
    pub scored: bool,
}

/// Some objects of the documents of a shard, or of the objects of another `nested` field.
pub struct Objects {
    path: String,
    objects: Vec<Object>,
}

struct Object {
    parent: DocAddress,
    /// The `_id` of its document.
    id: Arc<str>,
    /// Its JSON, when it has objects of its own.
    value: Value,
}

impl Objects {
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn parent(&self, object: DocId) -> DocAddress {
        self.objects[object as usize].parent
    }
}

/// Calls `visit` with the objects `read` asks for, in batches, each with the context the inner query runs in: those of
/// every document that may match. All objects of a document are in one batch. With none it is called
/// once without objects, for the errors of the inner query.
///
/// Text scores with the statistics of all objects when the shard has few documents; otherwise with those of the
/// shard, in which a document counts once.
///
/// # Errors
///
/// Those of `visit`, and the memory limit's.
pub fn each(
    ctx: &Context<'_>,
    read: Reading<'_>,
    visit: &mut dyn FnMut(&Context<'_>, &Objects) -> Result<(), IndexError>,
) -> Result<(), IndexError> {
    let weighed = read.scored && candidates::is_weighed(ctx.mappings, &read.query.query);
    let few = ctx.nesting.scope.is_some() || ctx.searcher.num_docs() <= WEIGHED_DOCS;
    if weighed && few && ctx.peers.is_empty() {
        let mut batch = Batch::new(ctx, read)?;
        if batch.fill(&everything(ctx)?, WEIGHED_OBJECTS)?.is_empty() {
            return batch.visit(&[], visit);
        }
    }
    let found = if ctx.nesting.scope.is_some() {
        everything(ctx)?
    } else {
        let mut all = ctx.nesting.within.to_vec();
        all.push(candidates::relaxed(ctx, &read.query.query)?);
        candidates::find(ctx, all)?
    };
    let mut parents = found.as_slice();
    let peers = match ctx.peers {
        [] if weighed => std::slice::from_ref(ctx.searcher),
        peers => peers,
    };
    loop {
        let mut batch = Batch::new(ctx, read)?;
        parents = batch.fill(parents, BATCH)?;
        batch.visit(peers, visit)?;
        if parents.is_empty() || stop::now() {
            return Ok(());
        }
    }
}

/// Every document of `ctx`.
fn everything(ctx: &Context<'_>) -> Result<Vec<DocAddress>, IndexError> {
    candidates::find(ctx, Vec::new())
}

/// Objects as they are read.
struct Batch<'a> {
    ctx: &'a Context<'a>,
    reading: Reading<'a>,
    /// The path from each `nested` field to the next, from the scope down to the objects.
    steps: Vec<String>,
    /// The `nested` fields inside the objects, whose objects are not theirs.
    deeper: Vec<String>,
    /// The fields to index, or every field.
    fields: Option<Vec<&'a str>>,
    objects: Vec<Object>,
    index: Memory,
    /// Gives the memory back when the batch is dropped.
    charge: Charge,
}

impl<'a> Batch<'a> {
    fn new(ctx: &'a Context<'a>, reading: Reading<'a>) -> Result<Self, IndexError> {
        let path = &reading.query.path;
        let mut at = ctx.nesting.scope.map_or("", Objects::path);
        let mut steps = Vec::new();
        for level in levels(ctx.mappings, at, path) {
            steps.push(level[at.len()..].trim_start_matches('.').to_owned());
            at = level;
        }
        Ok(Self {
            ctx,
            reading,
            steps,
            deeper: nested_in(ctx.mappings, path),
            fields: candidates::reads(&reading.query.query),
            objects: Vec::new(),
            index: Memory::new(ctx.searcher.schema(), ctx.schema)?,
            charge: Charge::new(),
        })
    }

    /// Reads the objects of `parents` until there are `most`, and gives the parents left.
    fn fill<'p>(
        &mut self,
        parents: &'p [DocAddress],
        most: usize,
    ) -> Result<&'p [DocAddress], IndexError> {
        for (place, parent) in parents.iter().enumerate() {
            if self.objects.len() >= most {
                return Ok(&parents[place..]);
            }
            if place % 1024 == 0 {
                self.charge.check("nested")?;
                if stop::now() {
                    break;
                }
            }
            if let Some(outer) = self.ctx.nesting.scope {
                let object = &outer.objects[parent.doc_id as usize];
                self.read(*parent, &object.id, &object.value, 0)?;
            } else {
                let (id, source) = self.document(*parent)?;
                self.read(*parent, &id, &source, 0)?;
            }
        }
        Ok(&[])
    }

    /// The `_id` and `_source` of a document of the shard.
    fn document(&self, address: DocAddress) -> Result<(Arc<str>, Value), IndexError> {
        let doc: TantivyDocument = self
            .ctx
            .searcher
            .doc(address)
            .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
        let id = doc.get_first(self.ctx.schema.id);
        let source = doc.get_first(self.ctx.schema.source);
        Ok((
            id.and_then(|id| id.as_str()).unwrap_or_default().into(),
            source
                .and_then(|source| source.as_bytes())
                .and_then(|source| serde_json::from_slice(source).ok())
                .unwrap_or_default(),
        ))
    }

    /// Adds the objects in `value`, an object `depth` `nested` fields down.
    fn read(
        &mut self,
        parent: DocAddress,
        id: &Arc<str>,
        value: &Value,
        depth: usize,
    ) -> Result<(), IndexError> {
        let Some(step) = self.steps.get(depth) else {
            return Ok(());
        };
        let mut found = Vec::new();
        objects_at(value, step, &mut found);
        for object in found {
            if depth + 1 == self.steps.len() {
                self.add(parent, id, object)?;
            } else {
                self.read(parent, id, object, depth + 1)?;
            }
        }
        Ok(())
    }

    fn add(&mut self, parent: DocAddress, id: &Arc<str>, object: &Value) -> Result<(), IndexError> {
        let path = &self.reading.query.path;
        let mut values = fields::of_object(self.ctx.mappings, path, object, &self.deeper);
        let mut named = Some(&**id);
        if let Some(fields) = &self.fields {
            values.retain(|(path, _)| {
                let read = |field: &&str| *field == path || is_under(path, field);
                fields.iter().any(read)
            });
            named = named.filter(|_| fields.contains(&candidates::ID));
        }
        self.index.add(named, &values)?;
        breaker::grew(2 * breaker::size_of(object) + size_of::<Object>());
        self.objects.push(Object {
            parent,
            id: Arc::clone(id),
            value: if self.deeper.is_empty() {
                Value::Null
            } else {
                object.clone()
            },
        });
        Ok(())
    }

    /// Calls `visit` with the objects, as a query scored with the statistics of `peers` sees them.
    fn visit(
        self,
        peers: &[Searcher],
        visit: &mut dyn FnMut(&Context<'_>, &Objects) -> Result<(), IndexError>,
    ) -> Result<(), IndexError> {
        self.charge.check("nested")?;
        let searcher = self.index.searcher()?;
        let objects = Objects {
            path: self.reading.query.path.clone(),
            objects: self.objects,
        };
        let ctx = Context {
            searcher: &searcher,
            peers,
            nesting: Nesting {
                scope: Some(&objects),
                within: &[],
                unscored: !self.reading.scored,
            },
            ..*self.ctx
        };
        visit(&ctx, &objects)
    }
}

/// The `nested` fields inside the one at `path`.
fn nested_in(mappings: &Mappings, path: &str) -> Vec<String> {
    let fields = mappings.options.keys();
    fields
        .filter(|field| is_under(field, path) && mappings.is_nested(field))
        .cloned()
        .collect()
}

/// The objects at the dotted `path` in `value`: those of an array one by one, a name with dots read as a path.
fn objects_at<'v>(value: &'v Value, path: &str, out: &mut Vec<&'v Value>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| objects_at(item, path, out)),
        Value::Object(_) if path.is_empty() => out.push(value),
        Value::Object(fields) => {
            for (name, value) in fields {
                match path.strip_prefix(name.as_str()) {
                    Some("") => objects_at(value, "", out),
                    Some(rest) if rest.starts_with('.') => objects_at(value, &rest[1..], out),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}
