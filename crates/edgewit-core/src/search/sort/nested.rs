//! A sort by the values that some of a document's objects have (`nested`, ADR 0230). The keys of all documents that may
//! match are made before any is collected: from columns where they tell which value is which object's, and from the
//! objects in `_source` otherwise.

use std::cell::RefCell;

use tantivy::{DocAddress, DocId};

use super::{
    Key, SortField,
    resolve::On,
    script::of_objects,
    values::{self, Chosen, One, Several},
};
use crate::{
    breaker::{Charge, Held, grew},
    error::IndexError,
    fields,
    mapping::FieldType,
    search::{
        aliased,
        column::points::Points,
        compile::Context,
        nested::{
            Nested, ScoreMode, aligned, candidates, is_under, levels, matches,
            objects::{self, Objects, Reading},
        },
        query::{Bool, Query},
        request::{Among, SortMode, SortSpec},
    },
};

/// The keys of documents, made before they are collected. One without a key has no value that counts.
#[derive(Debug)]
pub struct Picked {
    /// In the order of the documents.
    keys: Vec<(DocAddress, Key)>,
    /// Gives their memory back when they are dropped.
    _held: Held,
}

impl PartialEq for Picked {
    fn eq(&self, other: &Self) -> bool {
        self.keys == other.keys
    }
}

impl Picked {
    pub(super) fn of(&self, doc: DocAddress) -> Option<Key> {
        let place = self.keys.binary_search_by_key(&doc, |(at, _)| *at).ok()?;
        Some(self.keys[place].1.clone())
    }
}

/// The documents whose keys are asked for.
#[derive(Clone, Copy)]
pub enum Documents<'a> {
    /// Those that match a query.
    Matching(&'a Query),
    /// These, in order.
    These(&'a [DocAddress]),
}

/// The levels of `among`, outermost first; none when one of them has no path, as nothing counts then.
fn steps(among: Option<&Among>) -> Vec<(&str, &Among)> {
    let levels = std::iter::successors(among, |among| among.nested.as_deref());
    let steps = levels.map(|among| Some((among.path.as_deref()?, among)));
    steps.collect::<Option<_>>().unwrap_or_default()
}

/// Refuses what `spec` cannot take the values of on the index of `on`.
pub(super) fn check(on: &On<'_>, spec: &SortSpec) -> Result<(), IndexError> {
    let steps = steps(spec.among.as_ref());
    if steps.is_empty() {
        return Ok(());
    }
    if steps
        .iter()
        .skip(1)
        .any(|(_, among)| among.max_children.is_some())
    {
        let reason = "max_children is only supported on top level of nested sort";
        return Err(on.refuse(reason.to_owned()));
    }
    for (path, _) in steps {
        if !matches!(
            fields::lookup(on.mappings, path),
            Some(FieldType::Object(_))
        ) {
            return Err(on.refuse(format!(
                "[nested] failed to find nested object under path [{path}]"
            )));
        }
        if !on.mappings.is_nested(path) {
            return Err(on.refuse(format!(
                "[nested] nested object under path [{path}] is not of nested type"
            )));
        }
    }
    if spec.mode == Some(SortMode::Median) {
        return Err(IndexError::illegal_argument(
            "Unsupported sort mode: MEDIAN",
        ));
    }
    Ok(())
}

/// `fields` with the keys of `documents` for those that sort by the values of objects.
///
/// # Errors
///
/// Those of the filters, and the memory limit's.
pub fn pick(
    ctx: &Context<'_>,
    fields: &[SortField],
    documents: Documents<'_>,
) -> Result<Vec<SortField>, IndexError> {
    let mut fields = fields.to_vec();
    for field in &mut fields {
        if let Some(script) = &mut field.script {
            script.on(ctx)?;
        }
        let steps = steps(field.spec.among.as_ref());
        let is_script = field.script.is_some() && !steps.is_empty();
        if is_script
            || field.is_mapped && !steps.is_empty() && !is_every(ctx, &field.spec.field, &steps)
        {
            let keys = Picking::new(ctx, field, &steps).keys(ctx, documents)?;
            field.picked = Some(keys.into());
        }
    }
    Ok(fields)
}

/// Whether all the values that a document's column of `field` has count.
fn is_every(ctx: &Context<'_>, field: &str, steps: &[(&str, &Among)]) -> bool {
    let is_whole =
        |(_, among): &(_, &Among)| among.filter.is_none() && among.max_children.is_none();
    let above = levels(ctx.mappings, "", field);
    ctx.nesting.scope().is_none()
        && steps.iter().all(is_whole)
        && steps.is_sorted_by(|(outer, _), (inner, _)| is_under(inner, outer))
        && above.last() == steps.last().map(|(path, _)| path)
}

/// What the keys of one entry are made with.
struct Picking<'a> {
    field: &'a SortField,
    /// What the objects of each level match, outermost first; the last ones also have a value.
    levels: Vec<Nested>,
    most: Option<usize>,
}

/// Keys as they are made.
struct Keys {
    keys: Vec<(DocAddress, Key)>,
    charge: Charge,
}

impl<'a> Picking<'a> {
    fn new(ctx: &Context<'_>, field: &'a SortField, steps: &[(&str, &Among)]) -> Self {
        let mut levels: Vec<Nested> = steps
            .iter()
            .map(|(path, among)| {
                let every = Query::MatchAll { boost: 1.0 };
                let filter = among.filter.as_ref().unwrap_or(&every);
                Nested {
                    path: (*path).to_owned(),
                    query: aliased::inside(filter, ctx.mappings, Some(ctx.names))
                        .into_owned()
                        .into(),
                    score_mode: ScoreMode::None,
                    ignore_unmapped: false,
                    inner_hits: None,
                    boost: 1.0,
                }
            })
            .collect();
        if field.script.is_none()
            && let Some(last) = levels.last_mut()
        {
            let with_value = Query::Exists {
                field: field.spec.field.clone(),
                boost: 1.0,
            };
            *last.query = Query::Bool(Bool {
                filter: vec![(*last.query).clone(), with_value],
                boost: 1.0,
                ..Bool::default()
            });
        }
        Self {
            field,
            levels,
            most: steps.first().and_then(|(_, among)| among.max_children),
        }
    }

    fn keys(&self, ctx: &Context<'_>, documents: Documents<'_>) -> Result<Picked, IndexError> {
        let mut made = Keys {
            keys: Vec::new(),
            charge: Charge::new(),
        };
        let [first, deeper @ ..] = self.levels.as_slice() else {
            return Ok(made.finish());
        };
        let mut parents = match documents {
            Documents::These(documents) => documents.to_vec(),
            Documents::Matching(query) => {
                let all = [query, &*first.query].map(|query| candidates::relaxed(ctx, query));
                candidates::find(ctx, all.into_iter().collect::<Result<_, _>>()?)?
            }
        };
        let path = &deeper.last().unwrap_or(first).path;
        if self.field.script.is_none()
            && let Some((found, unread)) = aligned::down::down(ctx, &self.levels, &parents)?
        {
            self.read_columns(ctx, path, &found, &mut made)?;
            parents = unread;
        }
        let read = Reading {
            query: first,
            scored: false,
            scripted: self.field.script.is_some(),
            shown: None,
        };
        objects::each(ctx, &read, Some(&parents), &mut |ctx, objects| {
            let of = (0..).zip(objects.parents());
            let of: Vec<_> = of.map(|(object, _)| objects.parent(object)).collect();
            self.walk(ctx, (first, deeper), &of, &mut made)
        })?;
        Ok(made.finish())
    }

    /// The keys of the documents `found`, with a bit for each of their objects at `path` that counts. Where the documents
    /// do not tell which values are whose, each object has one.
    fn read_columns(
        &self,
        ctx: &Context<'_>,
        path: &str,
        found: &[(DocAddress, u64)],
        made: &mut Keys,
    ) -> Result<(), IndexError> {
        for docs in found.chunk_by(|a, b| a.0.segment_ord == b.0.segment_ord) {
            let segment = ctx.searcher.segment_reader(docs[0].0.segment_ord);
            let open = || values::open(self.field, segment);
            let columns = open().map_err(std::io::Error::other)?;
            let points = RefCell::default();
            let objects = aligned::told_objects(ctx, path, segment);
            let objects = objects.map_err(std::io::Error::other)?;
            let of_objects = match &objects {
                Some(objects) => open()
                    .and_then(|columns| objects.columns(segment, &self.field.spec.field, columns))
                    .map_err(std::io::Error::other)?,
                None => None,
            };
            for &(at, found) in docs {
                let chosen = self.most.map_or(found, |most| first(found, most));
                if let (Some(objects), Some(columns)) = (&objects, &of_objects) {
                    let inside = objects.inside(at.doc_id).zip(0..u64::BITS);
                    let inside = inside.filter(|(_, bit)| chosen >> bit & 1 == 1);
                    let docs: Vec<DocId> = inside.map(|(object, _)| object).collect();
                    let points = &points;
                    let of = Several {
                        columns,
                        points,
                        docs: &docs,
                    };
                    made.add(at, values::key(self.field, &of))?;
                    continue;
                }
                let of = One {
                    columns: &columns,
                    points: &points,
                    doc: at.doc_id,
                };
                made.add(at, values::key(self.field, &Chosen { of, chosen }))?;
            }
        }
        Ok(())
    }

    /// Goes from the objects of `ctx` that match `level` to those inside them, and makes keys of the innermost ones.
    /// `of` has the document that each object is in.
    fn walk(
        &self,
        ctx: &Context<'_>,
        (level, deeper): (&Nested, &[Nested]),
        of: &[DocAddress],
        made: &mut Keys,
    ) -> Result<(), IndexError> {
        let found = matches(ctx, &level.query)?;
        let found: Vec<DocId> = found.into_iter().map(|(object, _)| object).collect();
        let [next, deeper @ ..] = deeper else {
            return self.read_objects(ctx, &found, of, made);
        };
        let parents: Vec<DocAddress> = found.iter().map(|&at| DocAddress::new(0, at)).collect();
        let reads = match self.field.script {
            Some(_) => None,
            None => candidates::reads(&next.query),
        };
        let (searcher, objects): (_, Objects) = objects::of(ctx, &next.path, reads, &parents)?;
        let inside = objects.parents().map(|parent| of[parent as usize]);
        let inside: Vec<_> = inside.collect();
        let ctx = Context {
            searcher: &searcher,
            nesting: ctx.nesting.inside(&objects),
            ..*ctx
        };
        self.walk(&ctx, (next, deeper), &inside, made)
    }

    fn read_objects(
        &self,
        ctx: &Context<'_>,
        found: &[DocId],
        of: &[DocAddress],
        made: &mut Keys,
    ) -> Result<(), IndexError> {
        // The objects are one segment, or none.
        let [segment, ..] = ctx.searcher.segment_readers() else {
            return Ok(());
        };
        let columns = values::open(self.field, segment).map_err(std::io::Error::other)?;
        let points = RefCell::<Points>::default();
        let mut script = self.field.script.clone();
        if let Some(script) = &mut script {
            script.on(ctx)?;
        }
        let script = script.and_then(|script| script.open(segment));
        let parent = |object: DocId| of[object as usize];
        for docs in found.chunk_by(|a, b| parent(*a) == parent(*b)) {
            let most = self.most.unwrap_or(usize::MAX).min(docs.len());
            if let Some(script) = &script {
                made.add(
                    parent(docs[0]),
                    of_objects(self.field, script, &docs[..most]),
                )?;
                continue;
            }
            let values = Several {
                columns: &columns,
                points: &points,
                docs: &docs[..most],
            };
            made.add(parent(docs[0]), values::key(self.field, &values))?;
        }
        Ok(())
    }
}

/// The first `most` of the bits of `found`, from the lowest on.
fn first(found: u64, most: usize) -> u64 {
    let mut rest = found;
    for _ in 0..most.min(64) {
        rest &= rest.wrapping_sub(1);
    }
    found & !rest
}

impl Keys {
    fn add(&mut self, at: DocAddress, key: Option<Key>) -> Result<(), IndexError> {
        let Some(key) = key else { return Ok(()) };
        let text = match &key {
            Key::Text(Some(text)) => text.len(),
            _ => 0,
        };
        grew(size_of::<(DocAddress, Key)>() + text);
        self.keys.push((at, key));
        if self.keys.len().is_multiple_of(1024) {
            self.charge.check("sort")?;
        }
        Ok(())
    }

    fn finish(mut self) -> Picked {
        self.keys.sort_unstable_by_key(|(at, _)| *at);
        Picked {
            keys: self.keys,
            _held: self.charge.keep(),
        }
    }
}

#[cfg(test)]
mod tests;
