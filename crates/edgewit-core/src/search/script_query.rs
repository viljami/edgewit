//! `script`: the documents that a script says yes to (ADR 0488).
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/script/>

use edgewit_painless::value::Value;
use tantivy::{
    DocId, Score, SegmentReader, TERMINATED, TantivyError,
    fastfield::AliveBitSet,
    query::{EnableScoring, Explanation, Query as TantivyQuery, Scorer, Weight},
};

use super::{
    boolean::lazy::{Judge, Postponed},
    compile::{Compiled, Context},
    query::{self, Query, object, unsupported},
    scripted::{OnSegment, Scripted},
    uncreated,
};
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
    painless::{self, Definition, For},
    stop,
};

pub const NAME: &str = "script";

/// A parsed `script` query.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptQuery {
    pub script: Definition,
    pub boost: f32,
}

impl ScriptQuery {
    /// The query as Lucene shows it.
    #[must_use]
    pub fn describe(&self) -> String {
        format!("ScriptQuery({})", self.script.shown())
    }
}

/// Parses `{"script": {"script": {"source": "doc['price'].value > params.least", "params": {"least": 10}}}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a parameter that is missing or unknown, and those of [`painless::read`].
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let (mut script, mut boost) = (None, 1.0);
    for param in object(NAME, body)? {
        match (param.name.as_str(), &param.value.kind) {
            ("script", Kind::Array(_)) => {
                let why = "[script] query does not support an array of scripts. Use a bool query with a clause per script instead.";
                return Err(IndexError::parsing(why, param.value.pos));
            }
            ("script", _) => {
                script = Some(painless::read(&param.value).map_err(|why| *why.error)?);
            }
            ("boost", Kind::Number(_) | Kind::String(_)) => {
                boost = query::boost(NAME, &param.value)?;
            }
            ("_name", Kind::String(_) | Kind::Number(_)) => {}
            _ => return Err(unsupported(NAME, param)),
        }
    }
    let script = script.ok_or_else(|| {
        IndexError::parsing("script must be provided with a [script] filter", body.end)
    })?;
    Ok(Query::Script(Box::new(ScriptQuery { script, boost })))
}

/// `query` on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a script that cannot be made ready.
pub fn compile(ctx: &Context<'_>, query: &ScriptQuery) -> Result<Compiled, IndexError> {
    let script = Scripted::on(ctx, &query.script, For::Filter);
    Ok(Box::new(Asking {
        script: script.map_err(|why| uncreated::by(ctx, why))?,
        shown: query.describe(),
        boost: query.boost,
    }))
}

/// [`ScriptQuery`] on a shard.
#[derive(Debug, Clone)]
struct Asking {
    script: Scripted,
    shown: String,
    boost: f32,
}

impl TantivyQuery for Asking {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(AskingWeight(self.clone())))
    }
}

struct AskingWeight(Asking);

impl AskingWeight {
    fn asked(&self, reader: &SegmentReader, boost: Score) -> Asked {
        Asked {
            script: self.0.script.on_documents(reader),
            alive: reader.alive_bitset().cloned(),
            end: reader.max_doc(),
            doc: 0,
            score: self.0.boost * boost,
        }
    }
}

impl Weight for AskingWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(Postponed::new(self.asked(reader, boost))))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        if !self.asked(reader, 1.0).is_match(doc) {
            return Err(TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        let shown = self.0.shown.clone();
        Ok(Explanation::new_with_string(shown, self.0.boost))
    }
}

/// The documents of a segment that the script says yes to.
struct Asked {
    script: OnSegment,
    alive: Option<AliveBitSet>,
    end: DocId,
    doc: DocId,
    score: Score,
}

impl Judge for Asked {
    fn next_from(&mut self, target: DocId) -> DocId {
        self.doc = target;
        while self.doc < self.end {
            if stop::now() {
                break;
            }
            if self.is_match(self.doc) {
                return self.doc;
            }
            self.doc += 1;
        }
        self.doc = TERMINATED;
        TERMINATED
    }

    fn is_match(&mut self, doc: DocId) -> bool {
        let alive = self.alive.as_ref();
        if doc >= self.end || alive.is_some_and(|alive| alive.is_deleted(doc)) || stop::late() {
            return false;
        }
        self.doc = doc;
        match self.script.run(doc, 0.0) {
            Ok(answer) => matches!(answer, Value::Bool(true)),
            Err(error) => {
                stop::fail(error);
                false
            }
        }
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    fn score(&mut self) -> Score {
        self.score
    }

    fn size_hint(&self) -> u32 {
        self.end
    }
}
