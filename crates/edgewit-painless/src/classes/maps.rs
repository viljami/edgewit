//! `Map`, its entries, and what Painless adds to them.

use super::{
    Done, Listed, Native,
    entries::{entry, pair},
    given::{count, is, nothing, object, or_null, this, value},
    iterables::{add, grouped, holds},
};
use crate::{
    fault::{Fault, plain, thrown},
    map::{Kept, Map},
    run::{
        Run,
        access::{changing, map_of},
    },
    value::{MapKind, Object, Value, View, entries, equal},
};

/// A new map of `kind` with the entries of `from`, if there is one.
pub(super) fn made(run: &mut Run<'_>, from: Option<&Value>, kind: MapKind) -> Done {
    let kept = match kind {
        MapKind::Linked => Kept::Linked,
        MapKind::Tree => Kept::Sorted,
        MapKind::Hash | MapKind::Fixed | MapKind::Shown => Kept::Hashed,
    };
    let Some(from) = from else {
        return Ok(Value::map(kind, Map::new(kept)));
    };
    let given = map_of(from)?;
    let len = given.borrow().len();
    let mut map = if kept == Kept::Hashed {
        Map::for_items(kept, len)
    } else {
        Map::new(kept)
    };
    if kind == MapKind::Tree {
        map.by.clone_from(&given.borrow().by);
    }
    for entry in given.borrow().entries() {
        run.put_in(&mut map, entry.key.clone(), entry.value.clone())?;
    }
    Ok(Value::map(kind, map))
}

const COPY: (&str, Native) = ("def clone()", |run, of| {
    let kind = match object(of, 0)? {
        Object::Map(kind, _) => *kind,
        _ => MapKind::Hash,
    };
    made(run, of.first(), kind)
});

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.Map",
        has: MAP,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.AbstractMap",
        is: &["Map"],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.HashMap",
        is: &["AbstractMap"],
        makes: &[
            ("()", |run, _| made(run, None, MapKind::Hash)),
            ("(Map)", |run, of| {
                made(run, Some(value(of, 0)?), MapKind::Hash)
            }),
        ],
        has: &[COPY],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.LinkedHashMap",
        is: &["HashMap"],
        makes: &[
            ("()", |run, _| made(run, None, MapKind::Linked)),
            ("(Map)", |run, of| {
                made(run, Some(value(of, 0)?), MapKind::Linked)
            }),
        ],
        ..Listed::PLAIN
    },
];

const MAP: &[(&str, Native)] = &[
    ("void clear()", |_, of| {
        changing(&of[0])?.borrow_mut().clear();
        Ok(nothing())
    }),
    ("def compute(def,BiFunction)", |run, of| {
        let before = run.map_get(&of[0], &of[1])?;
        let after = run.call(&of[2], vec![of[1].clone(), before])?;
        keep(run, of, after)
    }),
    ("def computeIfAbsent(def,Function)", |run, of| {
        let before = run.map_get(&of[0], &of[1])?;
        if !before.is_null() {
            changing(&of[0])?;
            return Ok(before);
        }
        let made = run.call(&of[2], vec![of[1].clone()])?;
        if !made.is_null() {
            run.map_put(&of[0], of[1].clone(), made.clone())?;
        }
        Ok(made)
    }),
    ("def computeIfPresent(def,BiFunction)", |run, of| {
        let before = run.map_get(&of[0], &of[1])?;
        if before.is_null() {
            return Ok(before);
        }
        let after = run.call(&of[2], vec![of[1].clone(), before])?;
        keep(run, of, after)
    }),
    ("boolean containsKey(def)", |run, of| {
        if let Object::Lookup(lookup) = object(of, 0)? {
            return Ok(is(lookup.holds(value(of, 1)?)?));
        }
        Ok(is(run.map_find(&of[0], &of[1])?.is_some()))
    }),
    ("boolean containsValue(def)", |_, of| {
        Ok(is(map_of(&of[0])?
            .borrow()
            .entries()
            .any(|entry| equal(&entry.value, &of[1]))))
    }),
    ("Set entrySet()", |_, of| view(of, View::Entries)),
    ("void forEach(BiConsumer)", |run, of| {
        through(run, &of[0], |run, key, value| {
            run.call(&of[1], vec![key, value])
        })?;
        Ok(nothing())
    }),
    ("def get(def)", |run, of| run.map_get(&of[0], &of[1])),
    ("def getOrDefault(def,def)", |run, of| {
        Ok(run
            .map_find(&of[0], &of[1])?
            .unwrap_or_else(|| of[2].clone()))
    }),
    ("boolean isEmpty()", |_, of| {
        Ok(is(map_of(&of[0])?.borrow().is_empty()))
    }),
    ("Set keySet()", |_, of| view(of, View::Keys)),
    ("def merge(def,def,BiFunction)", |run, of| {
        let before = run.map_get(&of[0], &of[1])?;
        if before.is_null() {
            return keep(run, of, value(of, 2)?.clone());
        }
        let after = run.call(&of[3], vec![before, value(of, 2)?.clone()])?;
        keep(run, of, after)
    }),
    ("def put(def,def)", |run, of| {
        Ok(or_null(run.map_put(
            &of[0],
            of[1].clone(),
            of[2].clone(),
        )?))
    }),
    ("void putAll(Map)", |run, of| {
        changing(&of[0])?;
        for (key, value) in pairs(&of[1])? {
            run.map_put(&of[0], key, value)?;
        }
        Ok(nothing())
    }),
    ("def putIfAbsent(def,def)", |run, of| {
        let before = run.map_get(&of[0], &of[1])?;
        if before.is_null() {
            run.map_put(&of[0], of[1].clone(), of[2].clone())?;
        }
        Ok(before)
    }),
    ("def remove(def)", |run, of| {
        Ok(or_null(run.map_remove(&of[0], &of[1])?))
    }),
    ("boolean remove(def,def)", |run, of| {
        let is_it = run
            .map_find(&of[0], &of[1])?
            .is_some_and(|held| equal(&held, &of[2]));
        if is_it {
            run.map_remove(&of[0], &of[1])?;
        }
        Ok(is(is_it))
    }),
    ("def replace(def,def)", |run, of| {
        match run.map_find(&of[0], &of[1])? {
            Some(before) => {
                run.map_put(&of[0], of[1].clone(), of[2].clone())?;
                Ok(before)
            }
            None => Ok(nothing()),
        }
    }),
    ("boolean replace(def,def,def)", |run, of| {
        let is_it = run
            .map_find(&of[0], &of[1])?
            .is_some_and(|held| equal(&held, &of[2]));
        if is_it {
            run.map_put(&of[0], of[1].clone(), of[3].clone())?;
        }
        Ok(is(is_it))
    }),
    ("void replaceAll(BiFunction)", |run, of| {
        changing(&of[0])?;
        for (key, value) in pairs(&of[0])? {
            let new = run.call(&of[1], vec![key.clone(), value])?;
            run.map_put(&of[0], key, new)?;
        }
        Ok(nothing())
    }),
    ("int size()", |_, of| {
        Ok(count(map_of(&of[0])?.borrow().len()))
    }),
    ("Collection values()", |_, of| view(of, View::Values)),
    ("Object getByPath(String)", |run, of| {
        by_path(run, of, false)
    }),
    ("Object getByPath(String,Object)", |run, of| {
        by_path(run, of, true)
    }),
    ("List collect(BiFunction)", |run, of| {
        Ok(Value::list(collected(run, &of[0], &of[1])?))
    }),
    ("def collect(Collection,BiFunction)", |run, of| {
        for item in collected(run, &of[0], &of[2])? {
            add(run, &of[1], item)?;
        }
        Ok(of[1].clone())
    }),
    ("int count(BiPredicate)", |run, of| {
        Ok(count(found(run, of, usize::MAX, true)?.len()))
    }),
    ("def each(BiConsumer)", |run, of| {
        through(run, &of[0], |run, key, value| {
            run.call(&of[1], vec![key, value])
        })?;
        this(of)
    }),
    ("boolean every(BiPredicate)", |run, of| {
        Ok(is(found(run, of, 1, false)?.is_empty()))
    }),
    ("Map.Entry find(BiPredicate)", |run, of| {
        Ok(or_null(found(run, of, 1, true)?.pop()))
    }),
    ("Map findAll(BiPredicate)", |run, of| {
        let is_tree = matches!(object(of, 0)?, Object::Map(MapKind::Tree, _));
        let kind = if is_tree {
            MapKind::Tree
        } else {
            MapKind::Hash
        };
        let result = made(run, None, kind)?;
        for entry in found(run, of, usize::MAX, true)? {
            let (key, value) = pair(&entry)?;
            run.map_put(&result, key, value)?;
        }
        Ok(result)
    }),
    ("def findResult(BiFunction)", |run, of| {
        result(run, &of[0], &of[1], &Value::Null)
    }),
    ("def findResult(def,BiFunction)", |run, of| {
        result(run, &of[0], &of[2], &of[1])
    }),
    ("List findResults(BiFunction)", |run, of| {
        let mut found = collected(run, &of[0], &of[1])?;
        found.retain(|found| !found.is_null());
        Ok(Value::list(found))
    }),
    ("Map groupBy(BiFunction)", |run, of| {
        let mut groups = Map::new(Kept::Linked);
        for (key, value) in pairs(&of[0])? {
            let group = run.call(&of[1], vec![key.clone(), value.clone()])?;
            grouped(run, &mut groups, group, entry(&key, &value))?;
        }
        // Each group is a map of its own.
        let found: Vec<(Value, Value)> = groups
            .entries()
            .map(|group| (group.key.clone(), group.value.clone()))
            .collect();
        let result = made(run, None, MapKind::Linked)?;
        for (group, held) in found {
            let part = made(run, None, MapKind::Hash)?;
            for held in crate::value::items(&held).unwrap_or_default() {
                let (key, value) = pair(&held)?;
                run.map_put(&part, key, value)?;
            }
            run.map_put(&result, group, part)?;
        }
        Ok(result)
    }),
];

fn view(of: &[Value], view: View) -> Done {
    map_of(value(of, 0)?)?;
    Ok(Value::object(Object::View(view, value(of, 0)?.clone())))
}

/// Keeps `value` under the key that a method got, or takes the key out if the value is nothing.
fn keep(run: &mut Run<'_>, of: &[Value], value: Value) -> Done {
    if value.is_null() {
        run.map_remove(&of[0], &of[1])?;
    } else {
        run.map_put(&of[0], of[1].clone(), value.clone())?;
    }
    Ok(value)
}

/// The keys and values of a map.
pub(super) fn pairs(of: &Value) -> Result<Vec<(Value, Value)>, Fault> {
    let map = map_of(of)?.borrow();
    Ok(map
        .entries()
        .map(|entry| (entry.key.clone(), entry.value.clone()))
        .collect())
}

/// Calls `with` for each key and value; the map may not grow or shrink meanwhile.
fn through(
    run: &mut Run<'_>,
    of: &Value,
    mut with: impl FnMut(&mut Run<'_>, Value, Value) -> Done,
) -> Result<(), Fault> {
    let len = map_of(of)?.borrow().len();
    for (key, value) in pairs(of)? {
        with(run, key, value)?;
        if map_of(of)?.borrow().len() != len {
            return Err(plain("ConcurrentModificationException"));
        }
    }
    Ok(())
}

fn collected(run: &mut Run<'_>, of: &Value, with: &Value) -> Result<Vec<Value>, Fault> {
    let mut found = Vec::new();
    through(run, of, |run, key, value| {
        run.grow(size_of::<Value>())?;
        found.push(run.call(with, vec![key, value])?);
        Ok(nothing())
    })?;
    Ok(found)
}

/// Up to `most` entries for which the predicate gives `wanted`.
fn found(run: &mut Run<'_>, of: &[Value], most: usize, wanted: bool) -> Result<Vec<Value>, Fault> {
    let mut found = Vec::new();
    for entry in entries(&of[0]) {
        let (key, value) = pair(&entry)?;
        if holds(run, &of[1], vec![key, value])? == wanted {
            found.push(entry);
        }
        if found.len() == most {
            break;
        }
    }
    Ok(found)
}

fn result(run: &mut Run<'_>, of: &Value, with: &Value, other: &Value) -> Done {
    for (key, value) in pairs(of)? {
        let found = run.call(with, vec![key, value])?;
        if !found.is_null() {
            return Ok(found);
        }
    }
    Ok(other.clone())
}

/// `getByPath("a.0.b")` of a map or list, with what it gives for a path that is not there.
pub(super) fn by_path(run: &mut Run<'_>, of: &[Value], has_other: bool) -> Done {
    let illegal = |why: String| Err(thrown("IllegalArgumentException", why));
    let path = super::given::text(of, 1)?;
    if path.is_empty() {
        return illegal("Missing path".to_owned());
    }
    if path.ends_with('.') {
        return illegal(format!("Trailing '.' in path [{path}]"));
    }
    let mut at = of[0].clone();
    for (place, part) in path.split('.').enumerate() {
        if part.is_empty() {
            return illegal(format!("Extra '.' in path [{path}] at index [{place}]"));
        }
        let next = match &at {
            Value::Object(object) => match &**object {
                Object::Map(..) => run.map_find(&at, &Value::text(part))?,
                Object::Lookup(lookup) => {
                    let key = Value::text(part);
                    let is_there = lookup.holds(&key)?;
                    is_there.then(|| lookup.find(&key)).transpose()?
                }
                Object::List(..) => {
                    let Ok(index) = part.parse::<i32>() else {
                        return illegal(format!(
                            "Could not parse [{part}] as a int index into list at path [{path}] and index [{place}]"
                        ));
                    };
                    let len = super::iterables::list_of(&at)?.borrow().len();
                    if i32::try_from(len).is_ok_and(|len| len >= index) {
                        Some(run.dynamic(&at, "get", vec![Value::Int(index)])?)
                    } else {
                        None
                    }
                }
                _ => return illegal(no_container(&at, &path, place, part)),
            },
            _ => return illegal(no_container(&at, &path, place, part)),
        };
        match next {
            Some(next) => at = next,
            None if place < path.split('.').count() - 1 => {
                return illegal(format!(
                    "Container does not have [{part}], for non-terminal index [{place}] in path [{path}]"
                ));
            }
            None if has_other => return Ok(of[2].clone()),
            None => return illegal(format!("Could not find value at path [{path}]")),
        }
    }
    Ok(at)
}

fn no_container(of: &Value, path: &str, place: usize, part: &str) -> String {
    let class = if of.is_null() {
        "null".to_owned()
    } else {
        crate::value::class_of(of)
    };
    format!("Non-container [{class}] at [{part}], index [{place}] in path [{path}]")
}
