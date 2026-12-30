//! `scripted_metric` (ADR 0489): on each shard a script adds the documents of a bucket to a state, another makes a result of
//! it, and a last one makes one value of the results of all shards.
//! <https://docs.opensearch.org/3.10/aggregations/metric/scripted-metric/>

use std::sync::Arc;

use edgewit_painless::{
    Script,
    fault::HOLDS_ITSELF,
    map::{Kept, Map},
    value::{MapKind, Object, Value, compare, weight},
};
use serde_json::json;
use tantivy::DocId;

use super::{
    body::{self, mistyped, unknown},
    plan::Plan,
    reader::Reader,
    request::{Agg, AggKind},
    state::State,
};
use crate::{
    breaker,
    catalog::IndexMeta,
    error::IndexError,
    json_tree::{Kind, Node},
    painless::{self, Carried, Definition, For, run},
    scripts::Shelf,
    search::{compile::Context, scripted::Scripted},
    stop,
};
use live::{Handle, Live};

mod live;

pub const NAME: &str = "scripted_metric";

/// What the request says.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    init: Option<Definition>,
    map: Definition,
    combine: Option<Definition>,
    reduce: Option<Definition>,
    /// Params that all the scripts get, as JSON.
    params: String,
}

/// Reads the body of a `scripted_metric`.
///
/// # Errors
///
/// OpenSearch's parse errors.
pub fn parse(node: &Node) -> Result<AggKind, IndexError> {
    let (mut init, mut map, mut combine, mut reduce) = (None, None, None, None);
    let mut params = None;
    for field in node.fields().unwrap_or_default() {
        let part = match field.name.as_str() {
            "init_script" => &mut init,
            "map_script" => &mut map,
            "combine_script" => &mut combine,
            "reduce_script" => &mut reduce,
            "params" if matches!(field.value.kind, Kind::Object(_)) => {
                params = Some(field.value.to_text());
                continue;
            }
            "params" => return Err(mistyped(NAME, field)),
            _ => return Err(unknown(NAME, field)),
        };
        *part = Some(body::script(NAME, field)?);
    }
    let map = map.ok_or_else(|| IndexError::illegal_argument("Required [map_script]"))?;
    Ok(AggKind::Scripted(Box::new(Asked {
        init,
        map,
        combine,
        reduce,
        params: params.unwrap_or_else(|| "{}".to_owned()),
    })))
}

/// A script that sees no document, with its params.
#[derive(Debug)]
struct Part {
    script: Arc<Script>,
    definition: Definition,
}

impl Part {
    fn on(meta: &IndexMeta, definition: &Definition, context: For) -> Result<Self, IndexError> {
        let definition = crate::search::scripted::found(definition, &meta.scripts)?;
        Ok(Self {
            script: definition.ready(context)?,
            definition,
        })
    }

    fn run(&self, params: Value, of: Value) -> Result<Value, IndexError> {
        run(&self.script, self.definition.named(), vec![params, of])
    }
}

/// The scripts that a shard runs.
#[derive(Debug)]
pub struct Metric {
    init: Option<Part>,
    pub map: Scripted,
    /// The params of the script that adds documents.
    given: String,
    combine: Part,
    params: String,
}

impl Asked {
    /// The scripts of the aggregation `name`, ready to run on the shard of `ctx`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a script that is not there or a param that is given twice, and those of
    /// the scripts.
    pub fn on(&self, name: &str, ctx: &Context<'_>) -> Result<Metric, IndexError> {
        let needed = |part: &str| {
            IndexError::illegal_argument(format!("[{part}Script] must not be null: [{name}]"))
        };
        let combine = self.combine.as_ref().ok_or_else(|| needed("combine"))?;
        let reduce = self.reduce.as_ref().ok_or_else(|| needed("reduce"))?;
        let meta = ctx.names.meta;
        let init = self.init.as_ref();
        let metric = Metric {
            init: init
                .map(|init| Part::on(meta, init, For::Init))
                .transpose()?,
            map: Scripted::on(ctx, &self.map, For::Map)?,
            given: self.map.params().to_owned(),
            combine: Part::on(meta, combine, For::Combine)?,
            params: self.params.clone(),
        };
        let shared = painless::params_of(&self.params)?;
        for part in init.into_iter().chain([&self.map, combine, reduce]) {
            merged(part.params(), &shared)?;
        }
        Ok(metric)
    }
}

/// The script that makes one value of the results of all shards. It is looked at only then.
#[derive(Debug)]
pub struct Reduce {
    definition: Definition,
    params: String,
}

/// Gives `plans`, those of `aggs`, the stored scripts that an index of `meta` has at hand, and what makes one value of the
/// results of shards.
pub fn join(aggs: &[Agg], plans: &mut [Plan], meta: &IndexMeta) {
    for (agg, plan) in aggs.iter().zip(plans) {
        plan.scripts = meta.scripts.clone();
        if let AggKind::Scripted(asked) = &agg.kind
            && let Some(reduce) = &asked.reduce
        {
            plan.reduce = Some(Arc::new(Reduce {
                definition: reduce.clone(),
                params: asked.params.clone(),
            }));
        }
        join(&agg.subs, &mut plan.subs, meta);
    }
}

/// The params of a script, `own` as JSON, with those that it shares.
fn merged(own: &str, shared: &Value) -> Result<Value, IndexError> {
    let own = painless::params_of(own)?;
    if let (Value::Object(to), Value::Object(from)) = (&own, shared)
        && let (Object::Map(_, to), Object::Map(_, from)) = (&**to, &**from)
    {
        for entry in from.borrow().entries() {
            // Texts can always be compared.
            let before = to
                .borrow_mut()
                .put(entry.key.clone(), entry.value.clone(), &mut compare);
            if let (Ok(Some(_)), Value::Text(name)) = (before, &entry.key) {
                return Err(IndexError::illegal_argument(format!(
                    "Parameter name \"{name}\" used in both aggregation and script parameters"
                )));
            }
        }
    }
    Ok(own)
}

fn empty_map() -> Value {
    Value::map(MapKind::Hash, Map::new(Kept::Hashed))
}

/// Names the `part` of the aggregation whose script tried to put a list or a map into itself.
fn told(part: &str) -> impl Fn(IndexError) -> IndexError {
    move |error| {
        if error.reason == HOLDS_ITSELF {
            return IndexError::illegal_argument(format!("{HOLDS_ITSELF} ({part})"));
        }
        error
    }
}

/// What a bucket has: a state while the search runs, and the results of shards after.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Found {
    #[serde(skip)]
    live: Option<Handle>,
    results: Vec<Carried>,
}

impl Found {
    pub(super) fn merge(&mut self, more: Self) {
        self.results.extend(more.results);
    }

    /// The state, which the first document starts.
    fn started(&mut self, metric: &Metric) -> Result<&Handle, IndexError> {
        if self.live.is_none() {
            breaker::grew(live::LEAST);
            self.live = Some(Handle::new(Live::start(metric)?));
        }
        self.live
            .as_ref()
            .ok_or_else(|| IndexError::illegal_argument("a scripted_metric without a state"))
    }

    /// Makes the result of the shard, once all documents are in.
    fn end(&mut self, metric: &Metric) -> Result<(), IndexError> {
        if !self.results.is_empty() {
            return Ok(());
        }
        let result = self.started(metric)?.with(|live| live.end(metric))?;
        self.live = None;
        self.results.push(result);
        Ok(())
    }
}

/// Adds `docs` to the state of the bucket that has `found`. An error ends the search.
pub(super) fn collect(plan: &Plan, reader: &mut Reader, found: &mut Found, docs: &[DocId]) {
    if let Err(error) = add(plan, reader, found, docs) {
        stop::fail(error);
    }
}

fn add(plan: &Plan, reader: &Reader, found: &mut Found, docs: &[DocId]) -> Result<(), IndexError> {
    let (Some(metric), Some(on)) = (&plan.metric, &reader.metric) else {
        return Err(super::computed::on_read_objects());
    };
    if docs.is_empty() || stop::late() {
        return Ok(());
    }
    found.started(metric)?.with(|live| {
        for doc in docs {
            if stop::late() || breaker::tripped() {
                break;
            }
            live.add(on, reader.segment, (*doc, reader.score(on, *doc)))?;
        }
        Ok(())
    })
}

/// Makes the result of each bucket of `states`, a shard's of `aggs`.
///
/// # Errors
///
/// Those of the scripts.
pub fn settle(aggs: &[Agg], plans: &[Plan], states: &mut [State]) -> Result<(), IndexError> {
    if !is_in(aggs) {
        return Ok(());
    }
    for ((agg, plan), state) in aggs.iter().zip(plans).zip(states) {
        if let (State::Scripted(found), Some(metric)) = (&mut *state, &plan.metric) {
            if !stop::late() && !breaker::tripped() {
                found.end(metric)?;
            }
            continue;
        }
        for bucket in state.buckets_mut() {
            settle(&agg.subs, &plan.subs, &mut bucket.subs)?;
        }
    }
    Ok(())
}

/// Whether one of `aggs`, at any depth, is a `scripted_metric`.
fn is_in(aggs: &[Agg]) -> bool {
    let mut each = aggs.iter();
    each.any(|agg| matches!(agg.kind, AggKind::Scripted(_)) || is_in(&agg.subs))
}

/// The value of the aggregation, which its last script makes of what `found` has of each shard.
///
/// # Errors
///
/// Those of the script, as OpenSearch gives them once the shards have answered.
pub(super) fn shown(plan: &Plan, found: Found) -> Result<serde_json::Value, IndexError> {
    let value = match &plan.reduce {
        Some(reduce) if !stop::shown() => reduce
            .run(found, &plan.scripts)
            .map_err(IndexError::in_reduce)?,
        _ => serde_json::Value::Null,
    };
    breaker::grew(breaker::size_of(&value));
    Ok(json!({ "value": value }))
}

impl Reduce {
    fn run(&self, found: Found, scripts: &Shelf) -> Result<serde_json::Value, IndexError> {
        let definition = crate::search::scripted::found(&self.definition, scripts)?;
        let script = definition.ready(For::Reduce)?;
        let states: Vec<Value> = if found.results.is_empty() {
            // The bucket of a gap in a histogram.
            vec![Value::Null]
        } else {
            found.results.into_iter().map(Carried::into_value).collect()
        };
        let bytes = weight(&states).bytes;
        // The search fails for it once the bucket is made.
        if breaker::refuses(bytes) {
            return Ok(serde_json::Value::Null);
        }
        let params = merged(definition.params(), &painless::params_of(&self.params)?)?;
        let given = vec![params, Value::list(states)];
        let value = run(&script, definition.named(), given).map_err(told("reduce script"))?;
        // OpenSearch writes it down first, and knows how to write fewer values than it can show.
        Carried::of(&value, &|class| {
            format!("can not write type [class {class}]")
        })?;
        painless::left(&value)
    }
}
