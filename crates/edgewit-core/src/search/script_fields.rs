//! `script_fields`: what scripts give for each hit, under its `fields` (ADR 0488).
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/retrieve-specific-fields/#using-scripted-fields>

use std::collections::{HashMap, hash_map::Entry};

use edgewit_painless::{
    fault::HOLDS_ITSELF,
    value::{Object, Value as Given, items},
};
use serde_json::{Map, Value};
use tantivy::{DocAddress, SegmentOrdinal};

use super::{
    Target,
    compile::Context,
    request::{SearchRequest, unknown_key},
    scripted::{self, OnSegment, Scripted},
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind},
    painless::{self, Definition, For, left},
};

/// One of the `script_fields`.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptField {
    pub name: String,
    pub script: Definition,
    /// Whether a hit for which the script fails just lacks the field.
    pub ignore_failure: bool,
}

/// Reads `{"with_tax": {"script": "doc['price'].value * 1.24", "ignore_failure": true}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for anything else.
pub(super) fn parse(field: &Field) -> Result<Vec<ScriptField>, IndexError> {
    let fields = field.value.fields().ok_or_else(|| unknown_key(field))?;
    let one = |field: &Field| {
        let (name, found) = (&field.name, field.value.token());
        let Some(params) = field.value.fields() else {
            let why = format!("Expected [START_OBJECT] in [{name}] but found [{found}]");
            return Err(IndexError::parsing(why, field.value.pos));
        };
        let (mut script, mut ignore_failure) = (None, false);
        for param in params {
            match (param.name.as_str(), &param.value.kind) {
                ("script", Kind::Array(_)) => return Err(unknown_key(param)),
                ("script", _) => {
                    script = Some(painless::read(&param.value).map_err(|why| *why.error)?);
                }
                ("ignore_failure", _) => ignore_failure = super::request::flag(param)?,
                _ => return Err(unknown_key(param)),
            }
        }
        let script = script.ok_or_else(|| {
            let why = format!("[script_fields] [{name}] needs a [script]");
            IndexError::parsing(why, field.value.end)
        })?;
        Ok(ScriptField {
            name: name.clone(),
            script,
            ignore_failure,
        })
    };
    let mut read: Vec<ScriptField> = Vec::with_capacity(fields.len());
    for field in fields {
        let one = one(field)?;
        read.retain(|before| before.name != one.name);
        read.push(one);
    }
    Ok(read)
}

/// Refuses `fields` that the index of `ctx` cannot make ready, or that are more than it allows.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`, and those of [`Definition::ready`].
pub(super) fn check(fields: &[ScriptField], ctx: &Context<'_>) -> Result<(), IndexError> {
    let meta = ctx.names.meta;
    let (count, limit) = (fields.len(), meta.settings.max_script_fields());
    if count > limit {
        return Err(IndexError::illegal_argument(format!(
            "Trying to retrieve too many script_fields. Must be less than or equal to: [{limit}] but was [{count}]. This \
             limit can be set by changing the [index.max_script_fields] index level setting."
        )));
    }
    for field in fields {
        scripted::found(&field.script, &meta.scripts)?.ready(For::Field)?;
    }
    Ok(())
}

/// The scripts of a request on the segments that have hits.
#[derive(Default)]
pub(super) struct OnHits(HashMap<(usize, SegmentOrdinal), Vec<OnSegment>>);

impl OnHits {
    /// Adds what the scripts of `request` give for the document `at` of the target with the number `target` to `shown`.
    ///
    /// # Errors
    ///
    /// Those of the scripts, and of values that JSON has none for.
    pub(super) fn add(
        &mut self,
        request: &SearchRequest,
        (target, (meta, shard)): (usize, &Target),
        at: DocAddress,
        shown: &mut Map<String, Value>,
    ) -> Result<(), IndexError> {
        if request.script_fields.is_empty() {
            return Ok(());
        }
        let scripts = match self.0.entry((target, at.segment_ord)) {
            Entry::Occupied(ready) => ready.into_mut(),
            Entry::Vacant(free) => {
                let searcher = shard.searcher();
                let reader = searcher.segment_reader(at.segment_ord);
                let ready = request.script_fields.iter().map(|field| {
                    let script = (&field.script, For::Field);
                    let script = Scripted::of((meta, shard), &searcher, script)?;
                    Ok(script.on_documents(reader))
                });
                free.insert(ready.collect::<Result<_, IndexError>>()?)
            }
        };
        add(&request.script_fields, scripts, at, shown)
    }
}

/// Adds what `scripts`, which are those of `fields`, give for the document `at` of their segment to `shown`. A field that is
/// there already stays.
pub(super) fn add(
    fields: &[ScriptField],
    scripts: &[OnSegment],
    at: DocAddress,
    shown: &mut Map<String, Value>,
) -> Result<(), IndexError> {
    for (place, (field, script)) in fields.iter().zip(scripts).enumerate() {
        let given = match script.run(at.doc_id, 0.0) {
            Ok(given) => given,
            Err(_) if field.ignore_failure => continue,
            Err(error) if error.reason == HOLDS_ITSELF => {
                let why = format!("{HOLDS_ITSELF} (ScriptFieldsPhase leaf script {place})");
                return Err(IndexError::illegal_argument(why));
            }
            Err(error) => return Err(error),
        };
        if shown.contains_key(&field.name) {
            continue;
        }
        let values = match is_many(&given).then(|| items(&given)).flatten() {
            Some(items) => items.iter().map(left).collect::<Result<Vec<_>, _>>()?,
            None => vec![left(&given)?],
        };
        if !values.is_empty() {
            shown.insert(field.name.clone(), values.into());
        }
    }
    Ok(())
}

/// Whether `given` is a list or a set, whose values are those of the field.
fn is_many(given: &Given) -> bool {
    let Given::Object(object) = given else {
        return false;
    };
    matches!(&**object, Object::List(..) | Object::Set(..))
}
