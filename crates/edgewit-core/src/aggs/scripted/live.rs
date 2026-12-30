//! The state of a bucket while a search runs. What scripts hold is shared within a thread and cannot leave it, so a bucket has
//! only the number of its state.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
};

use edgewit_painless::{
    map::Map,
    value::{MapKind, Object, Value, Weight, compare, items, weight},
};
use tantivy::{DocId, SegmentOrdinal};

use super::{Metric, empty_map, merged, told};
use crate::{
    breaker,
    error::IndexError,
    painless::{Carried, params_of},
    search::scripted::OnSegment,
};

/// What OpenSearch counts for each bucket, about what a small state takes.
pub(super) const LEAST: usize = 5 * 1024;

/// What scripts may take before their state is weighed again.
const FEW: usize = 1024;

/// How deep params are copied.
const DEEPEST: usize = 500;

thread_local! {
    static STATES: RefCell<HashMap<u64, Rc<RefCell<Live>>>> = RefCell::default();
    static LAST: Cell<u64> = const { Cell::new(0) };
}

/// The number of a state, which ends with the last copy of it.
#[derive(Debug, Clone)]
pub(super) struct Handle(Arc<Number>);

#[derive(Debug)]
struct Number(u64);

impl Handle {
    pub(super) fn new(live: Live) -> Self {
        let number = LAST.get() + 1;
        LAST.set(number);
        STATES.with_borrow_mut(|states| states.insert(number, Rc::new(RefCell::new(live))));
        Self(Arc::new(Number(number)))
    }

    /// What `run` gives for the state.
    pub(super) fn with<T>(
        &self,
        run: impl FnOnce(&mut Live) -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        let live = STATES.with_borrow(|states| states.get(&self.0.0).cloned());
        let live = live.ok_or_else(|| {
            IndexError::illegal_argument("the state of a scripted_metric is on another thread")
        })?;
        let mut live = live.borrow_mut();
        run(&mut live)
    }
}

impl Drop for Number {
    fn drop(&mut self) {
        let gone = STATES.try_with(|states| states.try_borrow_mut().ok()?.remove(&self.0));
        // What it holds may end other states, so not while the map is borrowed.
        drop(gone);
    }
}

pub(super) struct Live {
    state: Value,
    /// The params of the script that adds documents, and as it has them in one segment.
    params: Value,
    here: Option<(SegmentOrdinal, Value)>,
    /// Those of the script that makes the result.
    last: Value,
    /// How many bytes were counted for the state.
    counted: usize,
    /// How many more its scripts took since, all of which it may hold.
    taken: usize,
}

impl Live {
    /// The state of a bucket without documents.
    pub(super) fn start(metric: &Metric) -> Result<Self, IndexError> {
        let shared = params_of(&metric.params)?;
        let state = empty_map();
        let last = merged(metric.combine.definition.params(), &shared)?;
        if let Some(init) = &metric.init {
            let params = merged(init.definition.params(), &shared)?;
            let left = init.run(params, state.clone());
            left.map_err(told("Scripted metric aggs init script"))?;
        }
        // The first script may have changed what is in the shared params.
        let params = copied(&merged(&metric.given, &shared)?, 0);
        let mut live = Self {
            state,
            params,
            here: None,
            last,
            counted: LEAST,
            taken: 0,
        };
        live.weigh();
        Ok(live)
    }

    /// Adds `doc`, which has the `score`, a document of `segment`.
    pub(super) fn add(
        &mut self,
        on: &OnSegment,
        segment: SegmentOrdinal,
        found: (DocId, f64),
    ) -> Result<(), IndexError> {
        let params = match &self.here {
            Some((here, params)) if *here == segment => params.clone(),
            _ => {
                let params = on.with_lookups(changed(&self.params, &Value::clone));
                self.here = Some((segment, params.clone()));
                params
            }
        };
        let added = on.add_to(&self.state, &params, found);
        self.taken += added.map_err(told("Scripted metric aggs map script"))?;
        if self.taken > FEW.max(self.counted / 8) {
            self.weigh();
        }
        Ok(())
    }

    /// Counts the state as large as it is, with the params, in which a script can keep something too. That happens when it may
    /// be an eighth larger than last time: then what is not counted yet is little, and a large state is not weighed for each
    /// document.
    fn weigh(&mut self) {
        let here = self.here.as_ref().map(|(_, params)| params);
        let kept = [&self.state, &self.params].into_iter().chain(here);
        let Weight { bytes, largest } = weight(&kept.cloned().collect::<Vec<_>>());
        breaker::grew(bytes.saturating_sub(self.counted));
        self.counted = self.counted.max(bytes);
        // The next entry may take it all at once.
        breaker::refuses(largest.saturating_mul(2));
        self.taken = 0;
    }

    /// The result of the shard.
    pub(super) fn end(&self, metric: &Metric) -> Result<Carried, IndexError> {
        let result = metric.combine.run(self.last.clone(), self.state.clone());
        let result = result.map_err(told("Scripted metric aggs combine script"))?;
        Carried::of(&result, &|class| {
            format!("Cannot write type [{class}] to stream")
        })
    }
}

/// A copy of `value` with copies of all lists and maps in it.
fn copied(value: &Value, depth: usize) -> Value {
    let Value::Object(object) = value else {
        return value.clone();
    };
    match &**object {
        _ if depth > DEEPEST => value.clone(),
        Object::Map(..) => changed(value, &|value| copied(value, depth + 1)),
        Object::List(..) => {
            let items = items(value).unwrap_or_default();
            Value::list(items.iter().map(|item| copied(item, depth + 1)).collect())
        }
        _ => value.clone(),
    }
}

/// A map of what `change` makes of each value of `params`, if that is one.
fn changed(params: &Value, change: &dyn Fn(&Value) -> Value) -> Value {
    let Value::Object(object) = params else {
        return params.clone();
    };
    let Object::Map(_, from) = &**object else {
        return params.clone();
    };
    let from = from.borrow();
    let mut map = Map::for_items(from.kept(), from.len());
    for entry in from.entries() {
        // They were compared before.
        let _ = map.put(entry.key.clone(), change(&entry.value), &mut compare);
    }
    Value::map(MapKind::Hash, map)
}
