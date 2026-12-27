//! `top_hits` of objects: the best objects of a bucket under `nested`. The documents are searched in the order of the
//! best object of each, and show theirs as inner hits, which [`Pages`] puts in one order. So many documents as hits are
//! asked for hold the best, unless objects are compared by several values: then more are read, until none that is left
//! can have a better one.

use std::cmp::Ordering;

use serde_json::{Map, Value, json};

use crate::{
    ip,
    search::request::{Missing, SearchRequest, SortSpec, is_default},
};

/// What the inner hits of each level are called.
pub const NAME: &str = "_top_hits";
/// The most documents read for a bucket.
const MOST: u64 = 10_000;
/// How many times as many are read when those before were too few.
const MORE: u64 = 8;

/// What a value that objects are compared by is.
#[derive(Debug, PartialEq)]
enum Kind {
    Score,
    /// Shown as text.
    Address,
    Other,
}

/// One value that objects are compared by.
#[derive(Debug)]
struct By {
    kind: Kind,
    descending: bool,
    missing_first: bool,
}

/// One object, and what it is compared by.
#[derive(Debug)]
struct Object {
    values: Vec<Value>,
    /// The index and the place of its document, for objects with equal values.
    place: (Value, Value),
    shown: Map<String, Value>,
}

/// The documents read so far, and their best objects.
#[derive(Debug)]
pub struct Pages<'a> {
    request: &'a SearchRequest,
    by: Vec<By>,
    /// How many documents the next search is for.
    pub size: u64,
    best: Vec<Object>,
    max_score: Value,
}

impl<'a> Pages<'a> {
    /// For what `request`, a `top_hits`, asks for; `is_address` says whether a field has addresses.
    pub fn new(request: &'a SearchRequest, is_address: impl Fn(&str) -> bool) -> Self {
        let by = request.sort.iter().map(|spec| By {
            kind: match spec.field.as_str() {
                "_score" => Kind::Score,
                field if is_address(field) => Kind::Address,
                _ => Kind::Other,
            },
            descending: spec.descending,
            missing_first: spec.missing == Missing::First,
        });
        Self {
            request,
            by: by.collect(),
            size: request.from.saturating_add(request.size).clamp(1, MOST),
            best: Vec::new(),
            max_score: Value::Null,
        }
    }

    /// Takes the `hits` of a search for the documents, all of them in the order of their best objects, and the best
    /// score. Whether more documents are to be read, with a new `size`.
    pub fn take(&mut self, hits: Vec<Value>, max_score: Value) -> bool {
        let count = u64::try_from(hits.len()).unwrap_or(u64::MAX);
        let bound = hits.last().map(|hit| values(&hit["sort"]));
        self.best.clear();
        self.max_score = max_score;
        for hit in hits {
            self.add(&hit);
        }
        let by = &self.by;
        self.best.sort_by(|a, b| {
            let index = |object: &Object| object.place.0.as_str().map(str::to_owned);
            compare(by, &a.values, &b.values)
                .then_with(|| index(a).cmp(&index(b)))
                .then_with(|| number(&a.place.1, &b.place.1))
        });
        let wanted = self.request.from.saturating_add(self.request.size);
        self.best
            .truncate(usize::try_from(wanted).unwrap_or(usize::MAX));
        let is_known = by.len() < 2
            || count < self.size
            || self.size == MOST
            || self
                .best
                .last()
                .zip(bound)
                .is_none_or(|(last, bound)| compare(by, &last.values, &bound).is_le());
        self.size = self.size.saturating_mul(MORE).min(MOST);
        !is_known
    }

    /// Adds the objects of the document `hit`.
    fn add(&mut self, hit: &Value) {
        let mut objects = Vec::new();
        innermost(hit, &mut objects);
        let is_scored = is_default(&self.request.sort);
        // The documents are sorted by their place too, unless they come by score.
        let place = hit["sort"].as_array().and_then(|sort| sort.last());
        let place = place.map(|place| (hit["_index"].clone(), place.clone()));
        let place = place.unwrap_or_default();
        for object in objects {
            let Value::Object(mut shown) = object else {
                continue;
            };
            let mut own = shown
                .remove("sort")
                .map_or_else(Vec::new, |sort| values(&sort))
                .into_iter();
            let values: Vec<Value> = self
                .by
                .iter()
                .map(|by| {
                    if by.kind == Kind::Score {
                        hit["_score"].clone()
                    } else {
                        own.next().unwrap_or_default()
                    }
                })
                .collect();
            for name in ["_version", "_explanation", "_shard", "_node"] {
                if let Some(value) = hit.get(name) {
                    shown.insert(name.to_owned(), value.clone());
                }
            }
            let has_score = is_scored || self.request.track_scores;
            let score = has_score.then(|| hit["_score"].clone());
            shown.insert("_score".to_owned(), score.into());
            if !is_scored {
                shown.insert("sort".to_owned(), values.clone().into());
            }
            self.best.push(Object {
                values,
                place: place.clone(),
                shown,
            });
        }
    }

    /// The answer for a bucket of `total` objects.
    #[must_use]
    pub fn shown(self, total: &Value) -> Value {
        let from = usize::try_from(self.request.from).unwrap_or(usize::MAX);
        let hits: Vec<Value> = self
            .best
            .into_iter()
            .skip(from)
            .map(|object| object.shown.into())
            .collect();
        let is_scored = is_default(&self.request.sort) || self.request.track_scores;
        json!({"hits": {
            "total": {"value": total, "relation": "eq"},
            "max_score": if is_scored { self.max_score } else { Value::Null },
            "hits": hits,
        }})
    }
}

/// The entries of `sort` that the objects of one document are sorted by, whose score they share.
#[must_use]
pub fn of_objects(sort: &[SortSpec]) -> Vec<SortSpec> {
    let own = sort.iter().filter(|spec| spec.field != "_score");
    own.cloned().collect()
}

/// Adds the hits inside `hit` that have none inside them.
fn innermost(hit: &Value, found: &mut Vec<Value>) {
    let inside = hit
        .get("inner_hits")
        .and_then(|inner| inner.get(NAME)?.pointer("/hits/hits")?.as_array());
    match inside {
        Some(hits) => hits.iter().for_each(|hit| innermost(hit, found)),
        None if hit.get("_nested").is_some() => found.push(hit.clone()),
        None => {}
    }
}

fn values(sort: &Value) -> Vec<Value> {
    sort.as_array().cloned().unwrap_or_default()
}

/// Which of two objects or documents with the values `a` and `b` comes first.
fn compare(by: &[By], a: &[Value], b: &[Value]) -> Ordering {
    let orders = by.iter().zip(a.iter().zip(b)).map(|(by, (a, b))| {
        let first = |is_a: bool| {
            if is_a == by.missing_first {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        };
        match (a.is_null(), b.is_null()) {
            (true, true) => Ordering::Equal,
            (true, false) => first(true),
            (false, true) => first(false),
            (false, false) => {
                let order = ascending(by, a, b);
                if by.descending {
                    order.reverse()
                } else {
                    order
                }
            }
        }
    });
    orders.fold(Ordering::Equal, Ordering::then)
}

fn ascending(by: &By, a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::String(a), Value::String(b)) if by.kind == Kind::Address => {
            ip::encode(a).cmp(&ip::encode(b))
        }
        (Value::String(a), Value::String(b)) => a.cmp(b),
        _ => number(a, b),
    }
}

fn number(a: &Value, b: &Value) -> Ordering {
    let whole = |value: &Value| {
        let signed = value.as_i64().map(i128::from);
        signed.or_else(|| value.as_u64().map(i128::from))
    };
    if let (Some(a), Some(b)) = (whole(a), whole(b)) {
        a.cmp(&b)
    } else {
        let float = |value: &Value| value.as_f64().unwrap_or_default();
        float(a).total_cmp(&float(b))
    }
}

#[cfg(test)]
mod tests;
