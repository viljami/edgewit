//! A feature whose template is a script (ADR 0497). It scores every document, by the document itself, by the features before
//! it, and by what the index knows of the words that its `term_stat` names.
//! <https://docs.opensearch.org/3.10/search-plugins/ltr/working-with-features/>

use std::sync::Arc;

use edgewit_ltr::feature::Feature as Stored;
use edgewit_painless::{
    classes::facts::{LOGGING, SUPPLIER},
    map::{Kept, Map},
    value::{MapKind, Object, Value, compare, show},
};
use num_traits::AsPrimitive;
use serde_json::{Map as JsonMap, Value as Json};
use tantivy::{DocId, Score, SegmentReader};

use super::{
    statistics::Aggregate,
    term_stat,
    words::{Places, Word},
};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    painless::{self, Definition, For, left, value_of, wrong_class},
    search::{
        compile::Context,
        scripted::{OnSegment, Scripted},
        uncreated,
    },
};

type Fields = JsonMap<String, Json>;

/// The language of a script that names none, which nobody has.
const NATIVE: &str = "native";

/// The param of a script with other names for the parameters of a search.
const RENAMED: &str = "extra_script_params";

/// A script with the parameters of a search.
#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    definition: Definition,
    words: Option<Words>,
}

/// The words that a script gets numbers of.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Words {
    analyzer: Option<String>,
    fields: Vec<String>,
    texts: Vec<String>,
}

/// The script of `feature`, its own params, and the names that it gives those of a search.
///
/// # Errors
///
/// 400 for a template that is no script, and 500 for names that are no object.
pub fn read(feature: &Stored) -> Result<(Definition, Fields, Fields), IndexError> {
    let node = painless::node(&feature.text())?;
    let definition = painless::read_as(&node, NATIVE).map_err(|stopped| *stopped.error)?;
    let mut params: Fields = serde_json::from_str(definition.params()).unwrap_or_default();
    let renamed = match params.remove(RENAMED) {
        None => JsonMap::new(),
        Some(Json::Object(renamed)) => renamed,
        Some(other) => return Err(not_a(&other, "java.util.Map")),
    };
    Ok((definition, params, renamed))
}

/// The refusal of `value`, which should be of the Java class `class`.
fn not_a(value: &Json, class: &str) -> IndexError {
    wrong_class(&value_of(value, MapKind::Hash), class)
}

impl Script {
    /// The script of `feature` for a search with `given`.
    pub(super) fn new(feature: &Stored, given: &Json) -> Result<Self, IndexError> {
        let (definition, mut params, renamed) = read(feature)?;
        let words = params.get("term_stat");
        let words = words.map(|words| Words::read(words, given)).transpose()?;
        let mut later = Vec::new();
        for name in &feature.params {
            let Some(value) = given.get(name) else {
                continue;
            };
            match renamed.get(name) {
                None => {
                    params.insert(name.clone(), value.clone());
                }
                Some(Json::String(other)) => later.push((other.clone(), value.clone())),
                Some(other) => return Err(not_a(other, "java.lang.String")),
            }
        }
        params.extend(later);
        Ok(Self {
            definition: definition.with_params(&params),
            words,
        })
    }
}

impl Words {
    /// `{"analyzer": "!standard", "fields": ["title"], "terms": "words"}`: a list, or the name of the parameter in `given`
    /// that has it. The name of an analyzer has a `!` before it.
    fn read(node: &Json, given: &Json) -> Result<Self, IndexError> {
        let Json::Object(words) = node else {
            return Err(not_a(node, "java.util.HashMap"));
        };
        let list = |name: &str| -> Result<Option<Vec<String>>, IndexError> {
            let listed = match words.get(name) {
                Some(Json::String(param)) => given.get(param),
                listed => listed.filter(|listed| listed.is_array()),
            };
            match listed {
                None | Some(Json::Null) => Ok(None),
                Some(Json::Array(items)) => {
                    items.iter().map(text).collect::<Result<_, _>>().map(Some)
                }
                Some(other) => Err(not_a(other, "java.util.ArrayList")),
            }
        };
        let analyzer = match words.get("analyzer").and_then(Json::as_str) {
            None => None,
            Some(name) => match (name.strip_prefix('!'), given.get(name)) {
                (Some(name), _) => Some(name.to_owned()),
                (None, None | Some(Json::Null)) => None,
                (None, Some(name)) => Some(text(name)?),
            },
        };
        let (Some(fields), Some(texts)) = (list("fields")?, list("terms")?) else {
            let why = "Term Stats injection requires fields and terms";
            return Err(IndexError::illegal_argument(why));
        };
        Ok(Self {
            analyzer,
            fields,
            texts,
        })
    }
}

fn text(of: &Json) -> Result<String, IndexError> {
    let text = of.as_str().map(str::to_owned);
    text.ok_or_else(|| not_a(of, "java.lang.String"))
}

/// A [`Script`] on a shard.
#[derive(Debug)]
pub(super) struct OnShard {
    script: Scripted,
    words: Option<Vec<Word>>,
    /// The names of all features.
    names: Arc<[Arc<str>]>,
}

impl OnShard {
    /// `script`, one of the features that have the `names`.
    pub(super) fn new(
        ctx: &Context<'_>,
        script: &Script,
        names: &Arc<[Arc<str>]>,
    ) -> Result<Self, IndexError> {
        let words = script.words.as_ref().map(|words| {
            let mut fields = words.fields.iter();
            if fields.any(|field| fields::lookup(ctx.mappings, field).is_none())
                && words.analyzer.is_none()
            {
                let why = "Cannot invoke \"org.opensearch.index.mapper.MappedFieldType.getTextSearchInfo()\" because \"fieldType\" is null";
                return Err(IndexError::of(ErrorKind::NullPointerException, why));
            }
            let of = (&*words.fields, &*words.texts);
            term_stat::words(ctx, of, words.analyzer.as_deref())
        });
        let words = words.transpose().map_err(|why| uncreated::by(ctx, why))?;
        let script = Scripted::on(ctx, &script.definition, For::Score);
        Ok(Self {
            script: script.map_err(|why| uncreated::by(ctx, why))?,
            words,
            names: Arc::clone(names),
        })
    }

    /// How an explanation tells of the score that it gave.
    pub(super) fn shown(&self) -> String {
        let shown = self.script.shown();
        format!("script score function, computed with script:\"{shown}\"")
    }

    /// The script on the documents of a segment.
    pub(super) fn on_segment(self: &Arc<Self>, reader: &SegmentReader) -> tantivy::Result<Running> {
        let words = self.words.iter().flatten();
        Ok(Running {
            on: self.script.on_documents(reader),
            places: words
                .map(|word| word.places(reader))
                .collect::<tantivy::Result<_>>()?,
            of: Arc::clone(self),
        })
    }
}

/// A script on a segment.
pub(super) struct Running {
    of: Arc<OnShard>,
    on: OnSegment,
    /// Where each of the words is, if it is in the segment.
    places: Vec<Option<Places>>,
}

impl Running {
    /// The score of `doc`, which is not before the last one, when the features have the scores `vector`. The script writes
    /// into `log` if the scores are logged.
    pub(super) fn score(
        &mut self,
        doc: DocId,
        vector: &[Score],
        log: Option<&Logged>,
    ) -> Result<Score, IndexError> {
        let names = self.of.names.iter().map(|name| Value::Text(name.clone()));
        let scores = vector.iter().map(|score| Value::Float(*score));
        let mut more = vec![
            ("feature_vector", map(names.zip(scores))),
            ("extra_logging", Logged::given(log)),
        ];
        if let Some(words) = &self.of.words {
            let (numbers, met) = numbers(words, &mut self.places, doc);
            let supplier = |value| Value::object(Object::Facts(SUPPLIER, vec![value]));
            more.extend([
                ("termStats", supplier(numbers)),
                ("matchCount", supplier(Value::Int(met))),
                ("uniqueTerms", Value::Int(int(words.len()))),
            ]);
        }
        let score = self.on.run_among(doc, more, log.is_some())?;
        let score = score.as_double().unwrap_or_default();
        if score < 0.0 {
            let shown = show(&Value::Double(score));
            let why = format!(
                "script score function must not produce negative scores, but got: [{shown}]"
            );
            return Err(IndexError::illegal_argument(why));
        }
        Ok(score.as_())
    }
}

/// What the index knows of `words`, a list for each kind of number, and how many of them `doc` has.
fn numbers(words: &[Word], places: &mut [Option<Places>], doc: DocId) -> (Value, i32) {
    let mut lists = [const { Vec::new() }; 5];
    let mut met = 0;
    for (word, places) in words.iter().zip(places) {
        let (mut numbers, mut count, mut position) = ([0.0; 3], 0.0, 0.0);
        // A word that is not in the segment has no numbers at all.
        if let Some(places) = places {
            numbers = [word.documents, word.idf, word.occurrences];
            if places.is_at(doc) {
                met += 1;
                count = places.count();
                position = Aggregate::Mean.of(&places.positions());
            }
        }
        let [documents, idf, occurrences] = numbers;
        let row = [documents, idf, count, occurrences, position];
        for (list, number) in lists.iter_mut().zip(row) {
            list.push(Value::Float(number));
        }
    }
    let names = ["df", "idf", "tf", "ttf", "tp"].map(Value::text);
    (map(names.into_iter().zip(lists.map(Value::list))), met)
}

/// A map in the order of its entries that no script can change.
fn map(entries: impl Iterator<Item = (Value, Value)>) -> Value {
    let mut map = Map::for_items(Kept::Linked, entries.size_hint().0);
    for (name, value) in entries {
        // Texts can always be compared.
        let _ = map.put(name, value, &mut compare);
    }
    Value::map(MapKind::Fixed, map)
}

fn int(of: usize) -> i32 {
    i32::try_from(of).unwrap_or(i32::MAX)
}

/// What the scripts of a set want the log to show of a document.
pub(super) struct Logged {
    map: Value,
    /// A list that has something once a script asked for the map.
    asked: Value,
}

impl Logged {
    pub(super) fn new() -> Self {
        Self {
            map: Value::map(MapKind::Hash, Map::new(Kept::Hashed)),
            asked: Value::list(Vec::new()),
        }
    }

    /// `extra_logging`, which gives a map only if there is a `log`.
    fn given(log: Option<&Self>) -> Value {
        let facts = log.map_or_else(
            || vec![Value::Null],
            |log| vec![log.map.clone(), log.asked.clone()],
        );
        Value::object(Object::Facts(LOGGING, facts))
    }

    /// What the scripts left; `None` when none asked for the map.
    pub(super) fn taken(&self) -> Result<Option<Json>, IndexError> {
        let is_asked = edgewit_painless::value::len(&self.asked).is_some_and(|len| len > 0);
        is_asked.then(|| left(&self.map)).transpose()
    }
}
