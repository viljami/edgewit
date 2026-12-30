//! Scripts that a search runs on its documents (ADR 0488). One is made ready on a shard, and runs on a segment, where it
//! reads the values of a document's fields as it asks for them.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use edgewit_painless::{Script, value::Value};
use tantivy::{DocAddress, DocId, Searcher, SegmentOrdinal, SegmentReader};

use super::{
    column::objects::Objects,
    compile::{Context, Place},
    nested::candidates,
};
use crate::{
    catalog::IndexMeta,
    date_math,
    error::IndexError,
    mapping::Mappings,
    painless::{Definition, For, run_with},
    shard::Shard,
    store::SchemaFields,
};
use live::Live;

mod helps;
mod live;
mod lives;
mod values;

/// A script on a shard.
#[derive(Clone)]
pub struct Scripted(Arc<OnShard>);

/// What a script reads.
struct OnShard {
    script: Arc<Script>,
    definition: Definition,
    context: For,
    meta: IndexMeta,
    /// The documents that the user may see, in order, if their role hides some and the script may be asked about any.
    shown: Option<Vec<DocAddress>>,
    /// The fields that it may read.
    mappings: Mappings,
    /// The `nested` field whose objects are the documents of `searcher`; empty when they are documents.
    scope: String,
    searcher: Searcher,
    schema: SchemaFields,
    shard: u32,
    now: i64,
}

impl std::fmt::Debug for Scripted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Scripted").field(&self.0.definition).finish()
    }
}

impl Scripted {
    /// The script of `definition`, ready to run for `context` on the shard of `ctx`.
    ///
    /// # Errors
    ///
    /// Those of [`Definition::ready`].
    pub fn on(
        ctx: &Context<'_>,
        definition: &Definition,
        context: For,
    ) -> Result<Self, IndexError> {
        let meta = ctx.names.meta;
        // The query of a role reads every field.
        if meta.masked_fields.is_some() && ctx.mappings.restricted.is_some() {
            return Err(IndexError::security(format!(
                "a script is not supported by Edgewit yet for a user whose roles mask fields (masked_fields) on [{}]",
                meta.name
            )));
        }
        let definition = found(definition, meta)?;
        if definition.may_change() {
            date_math::reads_now();
        }
        let script = definition.ready(context)?;
        Ok(Self(Arc::new(OnShard {
            script,
            shown: shown(ctx, context)?,
            definition,
            context,
            meta: meta.clone(),
            mappings: ctx.mappings.clone(),
            scope: ctx
                .nesting
                .scope()
                .map(|objects| objects.path().to_owned())
                .unwrap_or_default(),
            searcher: ctx.searcher.clone(),
            schema: ctx.schema,
            shard: ctx.shard,
            now: ctx.now,
        })))
    }

    /// [`Self::on`] for `shard` of an index, through `searcher`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::on`].
    pub fn of(
        (meta, shard): (&IndexMeta, &Shard),
        searcher: &Searcher,
        (definition, context): (&Definition, For),
    ) -> Result<Self, IndexError> {
        let ctx = Context::of((meta, shard), searcher, super::now());
        Self::on(&ctx, definition, context)
    }

    /// Whether the script looks at the score that the document has without it.
    #[must_use]
    pub fn needs_score(&self) -> bool {
        needs_score(&self.0.script)
    }

    /// The script as OpenSearch shows it.
    #[must_use]
    pub fn shown(&self) -> String {
        self.0.definition.shown()
    }

    /// The script on the documents of a segment.
    #[must_use]
    pub fn on_documents(&self, reader: &SegmentReader) -> OnSegment {
        self.on_segment(reader, None)
    }

    /// The script on the objects of a `nested` field.
    #[must_use]
    pub fn on_objects(&self, reader: &SegmentReader, objects: Arc<Objects>) -> OnSegment {
        self.on_segment(reader, Some(objects))
    }

    fn on_segment(&self, reader: &SegmentReader, objects: Option<Arc<Objects>>) -> OnSegment {
        let segments = self.0.searcher.segment_readers();
        let is_it = |other: &SegmentReader| other.segment_id() == reader.segment_id();
        let before = segments.iter().take_while(|other| !is_it(other));
        let number = before.clone().count();
        OnSegment {
            number: number.try_into().unwrap_or(SegmentOrdinal::MAX),
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            of: self.clone(),
            base: before.map(SegmentReader::max_doc).sum(),
            reader: reader.clone(),
            objects,
        }
    }
}

/// Whether `script` looks at the score that the document has without it.
#[must_use]
pub fn needs_score(script: &Script) -> bool {
    script.uses(SCORE)
}

/// The documents that the role of the user shows. A query may ask its script about a document before it knows that the role
/// hides it, and whether that ends in an error would tell something of it.
fn shown(ctx: &Context<'_>, context: For) -> Result<Option<Vec<DocAddress>>, IndexError> {
    let Some(role) = ctx.role else {
        return Ok(None);
    };
    if ctx.nesting.scope().is_some() {
        return Err(IndexError::security(
            "a script on [nested] objects is not supported by Edgewit yet for a user whose roles hide documents (dls)",
        ));
    }
    // The others run on documents that were found.
    if !matches!(context, For::Filter | For::Score | For::TermsSet) {
        return Ok(None);
    }
    let alone = Context {
        role: None,
        ..ctx.unscored()
    };
    candidates::matching(&alone, role).map(Some)
}

/// `definition`, looked up among the stored scripts if it names one.
///
/// # Errors
///
/// 404 `resource_not_found_exception` for one that is not there.
pub fn found(definition: &Definition, meta: &IndexMeta) -> Result<Definition, IndexError> {
    let mut definition = definition.clone();
    if let Some(scripts) = &meta.scripts.0 {
        definition.find(scripts)?;
    }
    Ok(definition)
}

impl OnShard {
    /// For what a script asks of the index as a query does.
    fn context(&self) -> Context<'_> {
        let of = (&self.searcher, self.schema);
        let place = Place::of(&self.meta);
        Context {
            shard: self.shard,
            ..place.context(&self.mappings, of, self.now)
        }
    }
}

/// The place of `_score` among the variables of a script.
const SCORE: usize = 2;

/// Tells the scripts on segments apart.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// A script on a segment. What it keeps from one document to the next cannot leave its thread ([`lives`]), as a scorer may.
pub struct OnSegment {
    id: u64,
    of: Scripted,
    reader: SegmentReader,
    /// Its place among the segments.
    number: SegmentOrdinal,
    /// How many documents of the shard are in the segments before.
    base: DocId,
    objects: Option<Arc<Objects>>,
}

impl OnSegment {
    /// What the script gives for `doc`, which has `score` without it.
    ///
    /// # Errors
    ///
    /// 400 `script_exception`.
    pub fn run(&self, doc: DocId, score: f64) -> Result<Value, IndexError> {
        self.explained(doc, score, false).map(|(value, _)| value)
    }

    /// [`Self::run`], and how the script itself explains it if it `is_asked` to.
    ///
    /// # Errors
    ///
    /// Those of [`Self::run`].
    pub fn explained(
        &self,
        doc: DocId,
        score: f64,
        is_asked: bool,
    ) -> Result<(Value, Option<String>), IndexError> {
        if !self.is_shown(doc) {
            return Ok((self.of.0.context.nothing(), None));
        }
        let live = lives::of(self.id, || Live::new(self));
        live.at(doc);
        let on = &*self.of.0;
        let given = live.given(on.context, score, is_asked);
        let help = |name: &str, of: &[Value]| live.help(name, of);
        let value = run_with(&on.script, on.definition.named(), given, &help)?;
        Ok((value, live.explanation()))
    }
}

impl OnSegment {
    fn is_shown(&self, doc: DocId) -> bool {
        let shown = self.of.0.shown.as_ref();
        shown.is_none_or(|shown| {
            let at = DocAddress::new(self.number, doc);
            shown.binary_search(&at).is_ok()
        })
    }
}

impl Drop for OnSegment {
    fn drop(&mut self) {
        lives::end(self.id);
    }
}
