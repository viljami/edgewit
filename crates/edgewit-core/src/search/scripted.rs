//! Scripts that a search runs on its documents (ADR 0488). One is made ready on a shard, and runs on a segment, where it
//! reads the values of a document's fields as it asks for them.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>

use std::{
    cmp::Ordering,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

use edgewit_painless::value::Value;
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
    painless::{Definition, For, Made, run_counted, run_with},
    restrict::Masked,
    scripts::Shelf,
    shard::Shard,
    stop,
    store::{SchemaFields, memory::Memory},
};
use formula::{Formula, Given};
use live::Live;

mod emitted;
mod formula;
mod helps;
mod live;
mod lives;
mod read;
mod values;

/// A script on a shard.
#[derive(Clone)]
pub struct Scripted(Arc<OnShard>);

/// A script that is ready, in its language.
enum Script {
    Painless(Arc<edgewit_painless::Script>),
    Formula(Formula),
}

/// What a script reads.
struct OnShard {
    script: Script,
    definition: Definition,
    context: For,
    meta: IndexMeta,
    /// The documents that the user may see, in order, if their role hides some and the script may be asked about any.
    shown: Option<Vec<DocAddress>>,
    /// The fields that it may read.
    mappings: Mappings,
    /// Those of them that it sees masked.
    masks: Option<Masked>,
    /// The fields whose words it may look up, when some are masked.
    searched: Option<Mappings>,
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
        // The query of a role reads every field as it is.
        let masks = ctx.mappings.restricted.is_some();
        let masks = masks.then(|| meta.masked_fields.clone()).flatten();
        let mappings = ctx.mappings.shown();
        let definition = found(definition, &meta.scripts)?;
        let script = match definition.made(context)? {
            Made::Painless(script) => Script::Painless(script),
            Made::Expression(read) => {
                let formula = Formula::new(read, (&definition, context), mappings)?;
                Script::Formula(formula)
            }
        };
        Ok(Self(Arc::new(OnShard {
            script,
            shown: shown(ctx, context)?,
            definition,
            context,
            meta: meta.clone(),
            searched: masks.is_some().then(|| ctx.mappings.searched().clone()),
            mappings: mappings.clone(),
            masks,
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

    /// An empty index in memory with the fields of the shard.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub(super) fn memory(&self) -> std::io::Result<Memory> {
        Memory::new(self.0.searcher.schema(), self.0.schema)
    }

    /// For a query on such an index, whose documents `mappings` describe and `searcher` reads.
    pub(super) fn among<'a>(
        &'a self,
        mappings: &'a Mappings,
        searcher: &'a Searcher,
    ) -> Context<'a> {
        Place::of(&self.0.meta).context(mappings, (searcher, self.0.schema), self.0.now)
    }

    /// Whether the script looks at the score that the document has without it.
    #[must_use]
    pub fn needs_score(&self) -> bool {
        match &self.0.script {
            Script::Painless(script) => script.uses(SCORE),
            Script::Formula(formula) => formula.needs_score(),
        }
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

    /// The script on the `objects` of the `nested` field at `path`, which have only their own values.
    #[must_use]
    pub fn on_objects(
        &self,
        reader: &SegmentReader,
        (path, objects): (&str, Arc<Objects>),
    ) -> OnSegment {
        self.on_segment(reader, Some((path.to_owned(), objects)))
    }

    fn on_segment(
        &self,
        reader: &SegmentReader,
        objects: Option<(String, Arc<Objects>)>,
    ) -> OnSegment {
        let segments = self.0.searcher.segment_readers();
        let is_it = |other: &SegmentReader| other.segment_id() == reader.segment_id();
        let before = segments.iter().take_while(|other| !is_it(other));
        let number = before.clone().count();
        OnSegment {
            number: number.try_into().unwrap_or(SegmentOrdinal::MAX),
            id: NEXT.fetch_add(1, Relaxed),
            of: self.clone(),
            base: before.map(SegmentReader::max_doc).sum(),
            reader: reader.clone(),
            objects,
        }
    }
}

/// Whether a script for a sort looks at the score that the document has without it. A formula gets 0 there.
#[must_use]
pub(crate) fn needs_score(script: &Made) -> bool {
    matches!(script, Made::Painless(script) if script.uses(SCORE))
}

/// The documents that the role of the user shows. A query may ask its script about a document before it knows that the role
/// hides it, and whether that ends in an error would tell something of it.
pub(super) fn shown(
    ctx: &Context<'_>,
    context: For,
) -> Result<Option<Vec<DocAddress>>, IndexError> {
    let Some(role) = ctx.role else {
        return Ok(None);
    };
    if ctx.nesting.scope().is_some() {
        return Err(IndexError::security(
            "a script on [nested] objects is not supported by Edgewit yet for a user whose roles hide documents (dls)",
        ));
    }
    // The others run on documents that were found.
    if !matches!(
        context,
        For::Filter | For::Score | For::TermsSet | For::Interval | For::Derived
    ) {
        return Ok(None);
    }
    let alone = Context {
        role: None,
        ..ctx.unscored()
    };
    candidates::matching(&alone, role).map(Some)
}

/// `definition`, looked up among the stored `scripts` if it names one. The answer of a search is not kept when its scripts may
/// give another one the next time.
///
/// # Errors
///
/// 404 `resource_not_found_exception` for one that is not there.
pub fn found(definition: &Definition, scripts: &Shelf) -> Result<Definition, IndexError> {
    let mut definition = definition.clone();
    if let Some(scripts) = &scripts.0 {
        definition.find(scripts)?;
    }
    if definition.may_change() {
        date_math::reads_now();
    }
    Ok(definition)
}

impl OnShard {
    /// The fields whose words the script may look up: a word that is found in a masked field would tell its value.
    fn searched(&self) -> &Mappings {
        self.searched.as_ref().unwrap_or(&self.mappings)
    }

    /// For what a script asks of the index as a query does.
    fn context(&self) -> Context<'_> {
        let of = (&self.searcher, self.schema);
        let place = Place::of(&self.meta);
        Context {
            shard: self.shard,
            ..place.context(self.searched(), of, self.now)
        }
    }
}

/// Looks at the clock after a run. Between two looks of the search there may be 1000 documents, for which a script can take hours.
fn passed() {
    let _ = stop::now();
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
    /// The objects that it runs on, with the path of their field.
    objects: Option<(String, Arc<Objects>)>,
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
        // The fields of a hit, and why it has its score, are made once the search has found its hits.
        let is_after = self.of.0.context == For::Field || is_asked;
        self.ran((doc, score), is_after, |live| {
            live.given(self.of.0.context, score, is_asked)
        })
    }

    /// [`Self::run`] with `more` among the params of the script. The time of the search does not count if it `is_after` it.
    ///
    /// # Errors
    ///
    /// Those of [`Self::run`].
    pub fn run_among(
        &self,
        doc: DocId,
        more: Vec<(&'static str, Value)>,
        is_after: bool,
    ) -> Result<Value, IndexError> {
        let ran = self.ran((doc, 0.0), is_after, |live| {
            let given = live.given(self.of.0.context, 0.0, false);
            live::put(&given[0], more);
            given
        });
        ran.map(|(value, _)| value)
    }

    /// The values that the script of a `derived` field gives for `doc`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::run`].
    pub fn emitted(&self, doc: DocId, is_after: bool) -> Result<Vec<Value>, IndexError> {
        let live = lives::of(self.id, || Live::new(self));
        drop(live.emitted.take());
        self.ran((doc, 0.0), is_after, |live| {
            live.given(For::Derived, 0.0, false)
        })?;
        Ok(live.emitted.take().values)
    }

    fn ran(
        &self,
        (doc, score): (DocId, f64),
        is_after: bool,
        given: impl FnOnce(&Live) -> Vec<Value>,
    ) -> Result<(Value, Option<String>), IndexError> {
        if !self.is_shown(doc) {
            return Ok((self.of.0.context.nothing(), None));
        }
        let live = lives::of(self.id, || Live::new(self));
        live.at(doc);
        let on = &*self.of.0;
        let script = match &on.script {
            Script::Painless(script) => script,
            Script::Formula(formula) => {
                let number = formula.run(&live.segment, Given { score, value: 0.0 })?;
                let is_filter = on.context == For::Filter;
                let is_no = number.partial_cmp(&0.0).is_some_and(Ordering::is_eq);
                let value = if is_filter {
                    Value::Bool(!is_no)
                } else {
                    Value::Double(number)
                };
                return Ok((value, None));
            }
        };
        let given = given(&live);
        let help = |name: &str, of: &[Value]| live.help(name, of);
        let value = run_with(script, on.definition.named(), given, &help)?;
        if !is_after {
            passed();
        }
        Ok((value, live.explanation()))
    }
}

impl OnSegment {
    /// The document of `doc`, an object of a `nested` field or a document itself.
    #[must_use]
    pub fn document(&self, doc: DocId) -> DocId {
        let objects = self.objects.as_ref();
        objects.map_or(doc, |(_, objects)| objects.document(doc))
    }

    /// What the script of an aggregation gives for `doc`, whose field has the `value`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::run`].
    pub fn value(&self, doc: DocId, score: f64, value: Value) -> Result<Value, IndexError> {
        if let Script::Formula(formula) = &self.of.0.script {
            return self.formula(formula, (doc, score), &value);
        }
        self.counted(doc, |live| live.given_value(score, value))
            .map(|(value, _)| value)
    }

    /// What `formula` gives for `doc`. OpenSearch reckons it once a document, with the first value of the field.
    fn formula(
        &self,
        formula: &Formula,
        (doc, score): (DocId, f64),
        value: &Value,
    ) -> Result<Value, IndexError> {
        let live = lives::of(self.id, || Live::new(self));
        if let Some((at, number)) = live.first.get()
            && at == doc
        {
            return Ok(Value::Double(number));
        }
        live.at(doc);
        let value = if formula.needs_value() {
            formula::number(value)?
        } else {
            0.0
        };
        let number = formula.run(&live.segment, Given { score, value })?;
        live.first.set(Some((doc, number)));
        Ok(Value::Double(number))
    }

    /// Adds `doc` to `state`, for a script with `params` that [`Self::with_lookups`] gave. The answer is about how many bytes
    /// more the state may take.
    ///
    /// # Errors
    ///
    /// Those of [`Self::run`].
    pub fn add_to(
        &self,
        state: &Value,
        params: &Value,
        (doc, score): (DocId, f64),
    ) -> Result<usize, IndexError> {
        self.counted(doc, |live| {
            live.given_state(score, params.clone(), state.clone())
        })
        .map(|(_, bytes)| bytes)
    }

    /// `params`, a map, with what a script looks up in a document of the segment.
    #[must_use]
    pub fn with_lookups(&self, params: Value) -> Value {
        lives::of(self.id, || Live::new(self)).with_lookups(params)
    }

    fn counted(
        &self,
        doc: DocId,
        given: impl FnOnce(&Live) -> Vec<Value>,
    ) -> Result<(Value, usize), IndexError> {
        let on = &*self.of.0;
        let Script::Painless(script) = &on.script else {
            return Ok((Value::Null, 0));
        };
        let live = lives::of(self.id, || Live::new(self));
        live.at(doc);
        let help = |name: &str, of: &[Value]| live.help(name, of);
        live.segment.read.set(0);
        let (value, bytes) = run_counted(script, on.definition.named(), given(&live), &help)?;
        passed();
        Ok((value, bytes.saturating_add(live.segment.read.take())))
    }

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
