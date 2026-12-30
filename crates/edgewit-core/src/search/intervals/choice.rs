//! The places that a script takes (ADR 0494).

use std::{
    cmp::Ordering,
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::Arc,
    time::Instant,
};

use edgewit_painless::{
    classes::facts::INTERVAL,
    value::{Object, Value},
};
use tantivy::{DocId, SegmentReader, fastfield::AliveBitSet, index::SegmentId};

use super::places::{Boxed, NO_MORE, Places};
use crate::{
    error::IndexError,
    painless::{Compiled, Definition, For},
    search::{compile::Context, scripted},
    stop,
};

/// A script that takes places. Two are the same if they are called the same, as in Lucene.
#[derive(Debug, Clone)]
pub struct Choice {
    name: String,
    asked: Option<Arc<Asked>>,
}

#[derive(Debug)]
struct Asked {
    script: Compiled,
    /// The documents that the user may see, in order, if their role hides some: whether the script fails for another would tell
    /// something of it.
    shown: Option<HashMap<SegmentId, Vec<DocId>>>,
}

impl Choice {
    /// The script of `definition` on the shard of `ctx`.
    ///
    /// # Errors
    ///
    /// Those of [`scripted::found`] and [`Compiled::new`].
    pub fn on(ctx: &Context<'_>, definition: &Definition) -> Result<Self, IndexError> {
        let script = scripted::found(definition, &ctx.names.meta.scripts)?;
        let script = Compiled::new(script, For::Interval)?;
        let segments = ctx.searcher.segment_readers();
        let shown = scripted::shown(ctx, For::Interval)?.map(|shown| {
            let mut documents: HashMap<SegmentId, Vec<DocId>> = HashMap::new();
            for at in shown {
                if let Some(reader) = usize::try_from(at.segment_ord)
                    .ok()
                    .and_then(|number| segments.get(number))
                {
                    let of_segment = documents.entry(reader.segment_id()).or_default();
                    of_segment.push(at.doc_id);
                }
            }
            documents
        });
        Ok(Self {
            asked: Some(Arc::new(Asked { script, shown })),
            ..Self::outline(definition)
        })
    }

    /// The script of `definition`, for what looks at no place.
    #[must_use]
    pub fn outline(definition: &Definition) -> Self {
        Self {
            name: definition.named().to_owned(),
            asked: None,
        }
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// Those of the places `part` of a segment that the script takes.
    pub(super) fn among(&self, part: Boxed, reader: &SegmentReader) -> Boxed {
        let Some(asked) = &self.asked else {
            return part;
        };
        let shown = asked.shown.as_ref();
        Box::new(Chosen {
            part,
            script: Arc::clone(asked),
            alive: reader.alive_bitset().cloned(),
            shown: shown.map(|shown| shown.get(&reader.segment_id()).cloned().unwrap_or_default()),
            is_asked: false,
        })
    }
}

impl PartialEq for Choice {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for Choice {}

impl PartialOrd for Choice {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Choice {
    fn cmp(&self, other: &Self) -> Ordering {
        self.name.cmp(&other.name)
    }
}

impl Hash for Choice {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}

struct Chosen {
    part: Boxed,
    script: Arc<Asked>,
    alive: Option<AliveBitSet>,
    shown: Option<Vec<DocId>>,
    /// Whether the script is asked about the places of the document.
    is_asked: bool,
}

impl Chosen {
    fn is_seen(&self, doc: DocId) -> bool {
        let alive = self.alive.as_ref();
        let shown = self.shown.as_ref();
        alive.is_none_or(|alive| alive.is_alive(doc))
            && shown.is_none_or(|shown| shown.binary_search(&doc).is_ok())
    }

    fn takes(&self) -> bool {
        let part = &self.part;
        let facts = [part.start(), part.end(), part.gaps()];
        let facts = facts.into_iter().map(Value::Int).collect();
        let given = vec![Value::object(Object::Facts(INTERVAL, facts))];
        match self.script.script.run(given, Instant::now()) {
            Ok(taken) => matches!(taken, Value::Bool(true)),
            Err(error) => {
                stop::fail(error);
                false
            }
        }
    }
}

impl Places for Chosen {
    fn seek(&mut self, target: DocId) -> DocId {
        self.part.seek(target)
    }

    fn enter(&mut self, doc: DocId) {
        self.is_asked = self.is_seen(doc);
        self.part.enter(doc);
    }

    fn next(&mut self) -> i32 {
        loop {
            let start = self.part.next();
            if start == NO_MORE || self.is_asked && !stop::now() && self.takes() {
                return start;
            }
        }
    }

    fn start(&self) -> i32 {
        self.part.start()
    }

    fn end(&self) -> i32 {
        self.part.end()
    }

    fn gaps(&self) -> i32 {
        self.part.gaps()
    }

    fn size_hint(&self) -> u32 {
        self.part.size_hint()
    }
}
