//! What a script on a segment gets for each document: its values, `doc` with the fields, and in some contexts the score, the
//! document itself and its stored fields under `params`.

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use edgewit_painless::{
    classes::{Done, scores::EXPLANATION},
    fault::Fault,
    types::Type,
    value::{Lookup, MapKind, Object, Value, compare},
};
use tantivy::{DocId, SegmentReader, TantivyDocument, schema::Value as _, store::StoreReader};

use super::{OnSegment, Scripted, emitted::Emitted, values::Field};
use crate::{
    error::IndexError,
    fields,
    painless::{For, fault_of, node, object, object_of, value_of},
    restrict,
    search::{column::objects::Objects, derived, fetch_fields::stored},
};

/// Blocks of stored documents kept decompressed: the matches come in order.
const BLOCKS: usize = 1;

/// A script's values on a segment.
pub(super) struct Live {
    pub(super) segment: Rc<Segment>,
    /// Made once a segment, as OpenSearch does: what a script puts there stays for the next document.
    params: OnceCell<Value>,
    doc: Value,
    explanation: Value,
    /// What a formula gave for the first value of a field in a document.
    pub(super) first: Cell<Option<(DocId, f64)>>,
    /// What the script said of the score.
    pub(super) explained: RefCell<Option<String>>,
    /// The values that the script of a `derived` field gave.
    pub(super) emitted: RefCell<Emitted>,
}

/// The document that a script looks at, and what was read of it.
pub(super) struct Segment {
    pub(super) of: Scripted,
    pub(super) reader: SegmentReader,
    pub(super) base: DocId,
    pub(super) objects: Option<(String, std::sync::Arc<Objects>)>,
    pub(super) doc: Cell<DocId>,
    /// About how many bytes were read for the script, which it may keep.
    pub(super) read: Cell<usize>,
    fields: RefCell<HashMap<String, Rc<Field>>>,
    store: OnceCell<StoreReader>,
    /// The document as it is on disk with its id, once a script asks for it.
    kept: RefCell<Option<(DocId, Rc<Stored>)>>,
}

impl std::fmt::Debug for Segment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Segment").field(&self.doc).finish()
    }
}

/// A stored document.
#[derive(Debug)]
pub(super) struct Stored {
    pub(super) id: String,
    pub(super) seq_no: i64,
    pub(super) source: Vec<u8>,
}

impl Live {
    pub(super) fn new(on: &OnSegment) -> Self {
        let segment = Rc::new(Segment {
            of: on.of.clone(),
            reader: on.reader.clone(),
            base: on.base,
            objects: on.objects.clone(),
            doc: Cell::new(0),
            read: Cell::default(),
            fields: RefCell::default(),
            store: OnceCell::new(),
            kept: RefCell::default(),
        });
        Self {
            doc: lookup(Doc(Rc::clone(&segment))),
            segment,
            params: OnceCell::new(),
            first: Cell::default(),
            explanation: explanation(),
            explained: RefCell::default(),
            emitted: RefCell::default(),
        }
    }

    /// Goes to `doc`.
    pub(super) fn at(&self, doc: DocId) {
        self.segment.doc.set(doc);
    }

    /// The variables of a script that takes the values of an aggregation: `value` is one of the field.
    pub(super) fn given_value(&self, score: f64, value: Value) -> Vec<Value> {
        let params = self.params.get_or_init(|| self.params(For::Values)).clone();
        vec![params, self.doc.clone(), Value::Double(score), value]
    }

    /// The variables of a script that adds the document to `state`, with `params` of its own ([`Self::with_lookups`]).
    pub(super) fn given_state(&self, score: f64, params: Value, state: Value) -> Vec<Value> {
        vec![params, self.doc.clone(), Value::Double(score), state]
    }

    /// The values of the script's variables in `context`, whose explanation counts if it `is_asked`.
    pub(super) fn given(&self, context: For, score: f64, is_asked: bool) -> Vec<Value> {
        let params = self.params.get_or_init(|| self.params(context)).clone();
        let mut given = vec![params, self.doc.clone()];
        if matches!(context, For::Score | For::NumberSort | For::StringSort) {
            given.push(Value::Double(score));
        }
        if context == For::Score {
            let explanation = is_asked.then(|| self.explanation.clone());
            given.push(explanation.unwrap_or(Value::Null));
        }
        given
    }

    fn params(&self, context: For) -> Value {
        let on = &self.segment.of.0;
        let own = node(on.definition.params()).ok();
        let own = own
            .as_ref()
            .and_then(|own| own.fields())
            .unwrap_or_default();
        if context == For::Filter {
            return object(own, MapKind::Fixed);
        }
        self.with_lookups(object(own, MapKind::Hash))
    }

    /// `params`, a map, with what a script looks up in the document.
    pub(super) fn with_lookups(&self, params: Value) -> Value {
        let segment = || Rc::clone(&self.segment);
        let more = [
            ("doc", self.doc.clone()),
            ("_doc", self.doc.clone()),
            ("_source", lookup(Source(segment(), RefCell::default()))),
            ("_fields", lookup(StoredFields(segment()))),
        ];
        put(&params, more);
        params
    }

    pub(super) fn explanation(&self) -> Option<String> {
        self.explained.take()
    }
}

/// Puts `more` into `params`, a map.
pub(super) fn put(params: &Value, more: impl IntoIterator<Item = (&'static str, Value)>) {
    if let Value::Object(params) = params
        && let Object::Map(_, map) = &**params
    {
        for (name, value) in more {
            // Texts can always be compared.
            let _ = map.borrow_mut().put(Value::text(name), value, &mut compare);
        }
    }
}

/// `explanation`, whose text the helper takes ([`Live::help`]).
fn explanation() -> Value {
    match Type::class(EXPLANATION) {
        Type::Class(class) => Value::object(Object::Plain(class, Cell::new(0))),
        _ => Value::Null,
    }
}

fn lookup(of: impl Lookup + 'static) -> Value {
    Value::object(Object::Lookup(Box::new(of)))
}

impl Segment {
    /// The field `name` in this segment.
    pub(super) fn field(&self, name: &str) -> Result<Rc<Field>, Fault> {
        self.opened(name).map_err(fault_of)
    }

    /// [`Self::field`] with the error as the index gives it.
    pub(super) fn opened(&self, name: &str) -> Result<Rc<Field>, IndexError> {
        if let Some(field) = self.fields.borrow().get(name) {
            return Ok(Rc::clone(field));
        }
        let field = Rc::new(Field::open(self, name)?);
        let mut fields = self.fields.borrow_mut();
        fields.insert(name.to_owned(), Rc::clone(&field));
        Ok(field)
    }

    /// The document of the shard that the script looks at: of an object, the one that it is in.
    fn document(&self) -> DocId {
        let doc = self.doc.get();
        let objects = self.objects.as_ref();
        objects.map_or(doc, |(_, objects)| objects.document(doc))
    }

    pub(super) fn stored(&self) -> Result<Rc<Stored>, IndexError> {
        let doc = self.document();
        if let Some((at, stored)) = &*self.kept.borrow()
            && *at == doc
        {
            return Ok(Rc::clone(stored));
        }
        let io = |error: tantivy::TantivyError| IndexError::from(std::io::Error::other(error));
        let store = if let Some(store) = self.store.get() {
            store
        } else {
            let opened = self.reader.get_store_reader(BLOCKS)?;
            self.store.get_or_init(|| opened)
        };
        let found: TantivyDocument = store.get(doc).map_err(io)?;
        let schema = self.of.0.schema;
        let first = |field| found.get_first(field);
        let stored = Stored {
            id: first(schema.id)
                .and_then(|id| id.as_str())
                .unwrap_or_default()
                .to_owned(),
            seq_no: first(schema.seq_no)
                .and_then(|seq_no| seq_no.as_u64())
                .and_then(|seq_no| i64::try_from(seq_no).ok())
                .unwrap_or_default(),
            source: first(schema.source)
                .and_then(|source| source.as_bytes())
                .unwrap_or_default()
                .to_vec(),
        };
        let read = self.read.get().saturating_add(stored.source.len());
        self.read.set(read);
        let stored = Rc::new(stored);
        *self.kept.borrow_mut() = Some((doc, Rc::clone(&stored)));
        Ok(stored)
    }

    /// Whether the index has the field `name`.
    fn has(&self, name: &str) -> bool {
        let mappings = &self.of.0.mappings;
        fields::is_metadata(name)
            || fields::lookup(mappings, name).is_some_and(is_leaf)
            || !matches!(derived::in_scripts(mappings, name), Ok(None))
    }
}

fn is_leaf(field: &crate::mapping::FieldType) -> bool {
    !matches!(field, crate::mapping::FieldType::Object(_))
}

/// The error for a field that the index does not have.
pub(super) fn no_field(name: &str) -> IndexError {
    IndexError::illegal_argument(format!("No field found for [{name}] in mapping"))
}

/// `doc`.
#[derive(Debug)]
struct Doc(Rc<Segment>);

impl Lookup for Doc {
    fn class(&self) -> &'static str {
        "org.opensearch.search.lookup.LeafDocLookup"
    }

    fn get(&self, key: &str) -> Done {
        let field = self.0.field(key)?;
        field.values(&self.0).map_err(fault_of)
    }

    fn has(&self, key: &str) -> bool {
        self.0.has(key)
    }
}

/// `params._source`: the document, read once a script looks at it.
#[derive(Debug)]
struct Source(Rc<Segment>, RefCell<Option<(DocId, Value)>>);

impl Lookup for Source {
    fn class(&self) -> &'static str {
        "java.util.HashMap"
    }

    fn get(&self, _: &str) -> Done {
        Ok(Value::Null)
    }

    fn has(&self, _: &str) -> bool {
        false
    }

    fn whole(&self) -> Option<Done> {
        let doc = self.0.document();
        if let Some((at, source)) = &*self.1.borrow()
            && *at == doc
        {
            return Some(Ok(source.clone()));
        }
        let read = || {
            let stored = self.0.stored()?;
            let source = restrict::shown(&self.0.of.0.meta, &stored.source);
            let source = serde_json::from_slice(&source).unwrap_or_default();
            Ok(object_of(&source, MapKind::Hash))
        };
        let source: Result<Value, IndexError> = read();
        if let Ok(source) = &source {
            *self.1.borrow_mut() = Some((doc, source.clone()));
        }
        Some(source.map_err(fault_of))
    }
}

/// `params._fields`: what is stored of fields beside the document.
#[derive(Debug)]
struct StoredFields(Rc<Segment>);

impl Lookup for StoredFields {
    fn class(&self) -> &'static str {
        "org.opensearch.search.lookup.LeafFieldsLookup"
    }

    fn get(&self, key: &str) -> Done {
        if !self.0.has(key) {
            return Err(fault_of(no_field(key)));
        }
        let read = || {
            let stored = self.0.stored()?;
            let kept = (stored.id.as_str(), stored.source.as_slice());
            let meta = &self.0.of.0.meta;
            stored::of_hit((meta, ""), kept, &[key.to_owned()])
        };
        let mut found = read().map_err(fault_of)?;
        let values = found.remove(key);
        let values = values.map_or_else(
            || Value::list(Vec::new()),
            |json| value_of(&json, MapKind::Hash),
        );
        Ok(Value::object(Object::Stored(values)))
    }

    fn has(&self, key: &str) -> bool {
        self.0.has(key)
    }
}
