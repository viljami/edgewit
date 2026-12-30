//! The objects of a `nested` field as an index of their own, in memory: one document each, with the values the
//! mappings give it, so that any query runs on it as on a shard.

use std::{borrow::Cow, sync::Arc};

use serde_json::Value;
use tantivy::{DocAddress, DocId, Searcher, TantivyDocument, schema::Value as _};

use super::{
    Nested, Nesting, candidates, is_under, levels,
    weighed::{self, counts_all},
};
use crate::{
    breaker::{self, Charge, Held},
    error::IndexError,
    fields::{self, Conflicts, ID, SEQ_NO},
    mapping::Mappings,
    search::{
        compile::Context,
        knn::{Found, Near},
        request::SearchRequest,
        statistics::Peers,
    },
    stop,
    store::memory::Memory,
};

/// How many objects are in memory at a time.
const BATCH: usize = 20_000;
/// The most objects read for that.
const WEIGHED_OBJECTS: usize = 100_000;

/// What to read the objects of a `nested` query for.
#[derive(Clone, Copy)]
pub struct Reading<'a> {
    pub query: &'a Nested,
    /// Whether their scores matter.
    pub scored: bool,
    /// Whether a script runs on them, which may read any field.
    pub scripted: bool,
    /// How the objects are shown, if they are.
    pub shown: Option<&'a SearchRequest>,
}

impl<'a> Reading<'a> {
    /// The fields the inner query and the order of the shown objects read, or `None` for every field.
    fn fields(&self, mappings: &'a Mappings) -> Option<Vec<Cow<'a, str>>> {
        let runs_script = |shown: &SearchRequest| {
            !shown.script_fields.is_empty() || shown.sort.iter().any(|spec| spec.script.is_some())
        };
        if self.scripted || self.shown.is_some_and(runs_script) {
            return None;
        }
        let mut fields = borrowed(candidates::reads(&self.query.query)?);
        let sort = self.shown.iter().flat_map(|shown| &shown.sort);
        fields.extend(sort.map(|spec| mappings.target(&spec.field)));
        Some(fields)
    }
}

/// Some objects of the documents of a shard, or of the objects of another `nested` field.
pub struct Objects {
    path: String,
    found: Vec<Object>,
    /// Gives their memory back when they are dropped.
    _held: Held,
}

struct Object {
    parent: DocAddress,
    /// Its place among the objects of each `nested` field from the root down to it.
    offsets: Vec<usize>,
    /// The document it is in.
    of: Arc<Whole>,
    /// Its JSON, when anything reads that.
    value: Value,
}

/// A document that objects are read from.
pub(super) struct Whole {
    at: DocAddress,
    id: String,
    seq_no: Option<u64>,
    /// The fields it ignored.
    conflicts: Conflicts,
}

impl Whole {
    /// Whether it ignored no field.
    pub(super) fn is_whole(&self) -> bool {
        self.conflicts.is_empty()
    }
}

impl Objects {
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The document or object each object is in, in order.
    pub fn parents(&self) -> impl Iterator<Item = DocId> {
        self.found.iter().map(|object| object.parent.doc_id)
    }

    #[must_use]
    pub fn parent(&self, object: DocId) -> DocAddress {
        self.found[object as usize].parent
    }

    /// The document that an object is in, however deep.
    #[must_use]
    pub fn document(&self, object: DocId) -> DocAddress {
        self.found[object as usize].of.at
    }

    #[must_use]
    pub fn offsets(&self, object: DocId) -> &[usize] {
        &self.found[object as usize].offsets
    }

    #[must_use]
    pub fn id(&self, object: DocId) -> &str {
        &self.found[object as usize].of.id
    }

    #[must_use]
    pub fn value(&self, object: DocId) -> &Value {
        &self.found[object as usize].value
    }
}

/// Calls `visit` with the objects `read` asks for, in batches, each with the context the inner query runs in: those of
/// `parents`, or of every document that may match. All objects of a document are in one batch. With none it is called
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
    read: &Reading<'_>,
    parents: Option<&[DocAddress]>,
    visit: &mut dyn FnMut(&Context<'_>, &Objects) -> Result<(), IndexError>,
) -> Result<(), IndexError> {
    let near = Near::new(ctx, Found::default());
    let (is_weighed, tell_words) = if read.scored {
        weighed::words(ctx, read.query)
    } else {
        (false, false)
    };
    let ctx = &Context {
        nesting: Nesting {
            near: ctx.nesting.near.or(Some(&near)),
            counts_objects: tell_words,
            ..ctx.nesting
        },
        ..*ctx
    };
    let weighed = is_weighed || candidates::counts_words(&read.query.query);
    let batch = |ctx| {
        // A saved query is read from the object that has it.
        let kept = read.shown.is_some() || candidates::has_nested(&read.query.query);
        Batch::new(
            ctx,
            &read.query.path,
            read.fields(ctx.mappings),
            (!read.scored, kept),
        )
    };
    if weighed && !ctx.nesting.counts_objects && counts_all(ctx) {
        let mut batch = batch(ctx)?;
        if batch.fill(&everything(ctx)?, WEIGHED_OBJECTS)?.is_empty() {
            return batch.visit(Peers::default(), visit);
        }
    }
    let found;
    let mut parents = match (parents, ctx.nesting.scope) {
        (Some(parents), _) => parents,
        (None, Some(_)) => {
            found = everything(ctx)?;
            &found
        }
        (None, None) => {
            found = self::parents(ctx, read.query)?;
            &found
        }
    };
    let mut peers = ctx.peers;
    if weighed && peers.searchers.is_empty() {
        peers.searchers = std::slice::from_ref(ctx.searcher);
    }
    let ctx = &Context {
        nesting: Nesting {
            counted: ctx.nesting.counted.or(Some(ctx.searcher)),
            ..ctx.nesting
        },
        ..*ctx
    };
    loop {
        let mut batch = batch(ctx)?;
        parents = batch.fill(parents, BATCH)?;
        batch.visit(peers, visit)?;
        if parents.is_empty() || stop::now() {
            return Ok(());
        }
    }
}

/// The documents that may match `nested`, in order.
///
/// # Errors
///
/// Those of the inner query.
pub fn parents(ctx: &Context<'_>, nested: &Nested) -> Result<Vec<DocAddress>, IndexError> {
    let mut all = ctx.nesting.within.to_vec();
    all.push(candidates::relaxed(ctx, &nested.query)?);
    candidates::find(ctx, all)
}

/// Every object at `path` of `parents`, documents or objects of `ctx`, with the values of `fields` or of all, and
/// the index of them.
///
/// # Errors
///
/// The memory limit's.
pub fn of(
    ctx: &Context<'_>,
    path: &str,
    fields: Option<Vec<&str>>,
    parents: &[DocAddress],
) -> Result<(Searcher, Objects), IndexError> {
    let mut batch = Batch::new(ctx, path, fields.map(borrowed), (true, false))?;
    batch.fill(parents, usize::MAX)?;
    batch.finish()
}

/// `fields` as [`Mappings::target`] gives them.
fn borrowed(fields: Vec<&str>) -> Vec<Cow<'_, str>> {
    fields.into_iter().map(Cow::from).collect()
}

/// Every document of `ctx`.
fn everything(ctx: &Context<'_>) -> Result<Vec<DocAddress>, IndexError> {
    candidates::find(ctx, Vec::new())
}

/// Objects as they are read.
struct Batch<'a> {
    ctx: &'a Context<'a>,
    /// The `nested` field of the objects.
    path: &'a str,
    /// Whether nobody reads the scores of the queries on them.
    unscored: bool,
    /// Whether anything reads their JSON.
    kept: bool,
    /// The path from each `nested` field to the next, from the scope down to the objects.
    steps: Vec<String>,
    /// The `nested` fields inside the objects, whose values are not theirs.
    deeper: Vec<String>,
    /// The fields to index, or every field.
    fields: Option<Vec<Cow<'a, str>>>,
    objects: Vec<Object>,
    index: Memory,
    charge: Charge,
}

impl<'a> Batch<'a> {
    fn new(
        ctx: &'a Context<'a>,
        path: &'a str,
        fields: Option<Vec<Cow<'a, str>>>,
        (unscored, kept): (bool, bool),
    ) -> Result<Self, IndexError> {
        let mut deeper = nested_in(ctx.mappings, path);
        let has_deeper = !deeper.is_empty();
        deeper.retain(|object| !ctx.mappings.holds(path, &format!("{object}.")));
        let mut at = ctx.nesting.scope.map_or("", Objects::path);
        let mut steps = Vec::new();
        for level in levels(ctx.mappings, at, path) {
            steps.push(level[at.len()..].trim_start_matches('.').to_owned());
            at = level;
        }
        Ok(Self {
            ctx,
            path,
            unscored,
            kept: kept || has_deeper,
            steps,
            deeper,
            fields,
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
            if place % 1024 == 0 || breaker::tripped() {
                self.charge.check("nested")?;
                if stop::now() {
                    break;
                }
            }
            if let Some(outer) = self.ctx.nesting.scope {
                let object = &outer.found[parent.doc_id as usize];
                self.read(
                    *parent,
                    &object.of,
                    &object.value,
                    0,
                    &mut object.offsets.clone(),
                )?;
            } else {
                let (of, source) = document(self.ctx, *parent)?;
                self.read(*parent, &of, &source, 0, &mut Vec::new())?;
            }
        }
        Ok(&[])
    }

    /// Adds the objects in `value`, an object `depth` `nested` fields down.
    fn read(
        &mut self,
        parent: DocAddress,
        of: &Arc<Whole>,
        value: &Value,
        depth: usize,
        offsets: &mut Vec<usize>,
    ) -> Result<(), IndexError> {
        let Some(step) = self.steps.get(depth) else {
            return Ok(());
        };
        if of.conflicts.cover(self.path) {
            return Ok(());
        }
        let mut found = Vec::new();
        objects_at(value, step, &mut found);
        for (offset, object) in found.into_iter().enumerate() {
            offsets.push(offset);
            if depth + 1 == self.steps.len() {
                self.add(parent, of, object, offsets.clone())?;
            } else {
                self.read(parent, of, object, depth + 1, offsets)?;
            }
            offsets.pop();
        }
        Ok(())
    }

    fn add(
        &mut self,
        parent: DocAddress,
        of: &Arc<Whole>,
        object: &Value,
        offsets: Vec<usize>,
    ) -> Result<(), IndexError> {
        let path = self.path;
        let mut values = fields::of_object(self.ctx.mappings.shown(), path, object, &self.deeper);
        values.retain(|(path, _)| !of.conflicts.cover(path));
        let (mut named, mut placed) = (Some(&*of.id), of.seq_no);
        if let Some(fields) = &self.fields {
            values.retain(|(path, _)| {
                let read = |field: &Cow<'_, str>| field == path || is_under(path, field);
                fields.iter().any(read)
            });
            let reads = |name: &str| fields.iter().any(|field| field == name);
            named = named.filter(|_| reads(ID));
            placed = placed.filter(|_| reads(SEQ_NO));
        }
        self.index.add((named, placed), &values)?;
        breaker::grew(2 * breaker::size_of(object) + size_of::<Object>());
        self.objects.push(Object {
            parent,
            offsets,
            of: Arc::clone(of),
            value: if self.kept {
                object.clone()
            } else {
                Value::Null
            },
        });
        Ok(())
    }

    /// Calls `visit` with the objects, as a query scored with the statistics of `peers` sees them.
    fn visit(
        self,
        peers: Peers<'_>,
        visit: &mut dyn FnMut(&Context<'_>, &Objects) -> Result<(), IndexError>,
    ) -> Result<(), IndexError> {
        let unscored = self.unscored;
        let ctx = self.ctx;
        let (searcher, objects) = self.finish()?;
        let ctx = Context {
            searcher: &searcher,
            peers,
            nesting: Nesting {
                depth: ctx.nesting.depth,
                scope: Some(&objects),
                within: &[],
                unscored,
                near: ctx.nesting.near,
                counted: ctx.nesting.counted,
                candidates: false,
                counts_objects: ctx.nesting.counts_objects,
            },
            ..*ctx
        };
        visit(&ctx, &objects)
    }

    /// The objects read, and the index of them.
    fn finish(self) -> Result<(Searcher, Objects), IndexError> {
        self.charge.check("nested")?;
        let searcher = self.index.searcher()?;
        let objects = Objects {
            path: self.path.to_owned(),
            found: self.objects,
            _held: self.charge.keep(),
        };
        Ok((searcher, objects))
    }
}

/// The document at `address`, and its `_source`.
///
/// # Errors
///
/// Any failure to read it.
pub(super) fn document(
    ctx: &Context<'_>,
    address: DocAddress,
) -> Result<(Arc<Whole>, Value), IndexError> {
    let doc: TantivyDocument = ctx
        .searcher
        .doc(address)
        .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
    let id = doc.get_first(ctx.schema.id);
    let seq_no = doc.get_first(ctx.schema.seq_no);
    let source = doc.get_first(ctx.schema.source);
    let source: Value = source
        .and_then(|source| source.as_bytes())
        .and_then(|source| serde_json::from_slice(source).ok())
        .unwrap_or_default();
    let whole = Whole {
        at: address,
        id: id.and_then(|id| id.as_str()).unwrap_or_default().to_owned(),
        seq_no: seq_no.and_then(|seq_no| seq_no.as_u64()),
        conflicts: source
            .as_object()
            .map(|document| Conflicts::of(ctx.mappings, document))
            .unwrap_or_default(),
    };
    Ok((Arc::new(whole), source))
}

/// The `nested` fields inside the one at `path`.
pub(super) fn nested_in(mappings: &Mappings, path: &str) -> Vec<String> {
    let fields = mappings.options.keys();
    fields
        .filter(|field| is_under(field, path) && mappings.is_nested(field))
        .cloned()
        .collect()
}

/// The objects at the dotted `path` in `value`: those of an array one by one, a name with dots read as a path.
pub(super) fn objects_at<'v>(value: &'v Value, path: &str, out: &mut Vec<&'v Value>) {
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
