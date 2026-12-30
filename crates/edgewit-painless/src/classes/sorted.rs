//! `TreeMap` and `TreeSet`, which keep their keys in order.

use super::{
    Done, Listed, Native,
    given::{or_null, truth},
    iterables::over,
    maps::{made as made_map, pairs},
    sets,
};
use crate::{
    fault::{Fault, plain},
    map::{Kept, Map},
    run::{Run, access::map_of},
    value::{MapKind, Object, Value, entries},
};

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.SortedMap",
        is: &["Map"],
        has: &[
            ("Comparator comparator()", comparator),
            ("def firstKey()", |_, of| {
                key(&edge(of, false)?.ok_or_else(none)?)
            }),
            ("SortedMap headMap(def)", |run, of| {
                part(run, of, None, Some((1, false)))
            }),
            ("def lastKey()", |_, of| {
                key(&edge(of, true)?.ok_or_else(none)?)
            }),
            ("SortedMap subMap(def,def)", |run, of| {
                part(run, of, Some((1, true)), Some((2, false)))
            }),
            ("SortedMap tailMap(def)", |run, of| {
                part(run, of, Some((1, true)), None)
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.NavigableMap",
        is: &["SortedMap"],
        has: MAP,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.TreeMap",
        is: &["AbstractMap", "NavigableMap"],
        makes: &[
            ("()", |run, _| made_map(run, None, MapKind::Tree)),
            ("(Comparator)", |_, of| {
                Ok(Value::map(MapKind::Tree, by(&of[0])))
            }),
        ],
        has: &[("def clone()", |run, of| {
            made_map(run, of.first(), MapKind::Tree)
        })],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.SortedSet",
        is: &["Set"],
        has: &[
            ("Comparator comparator()", comparator),
            ("def first()", |_, of| {
                key(&edge(of, false)?.ok_or_else(none)?)
            }),
            ("SortedSet headSet(def)", |run, of| {
                part(run, of, None, Some((1, false)))
            }),
            (
                "def last()",
                |_, of| key(&edge(of, true)?.ok_or_else(none)?),
            ),
            ("SortedSet subSet(def,def)", |run, of| {
                part(run, of, Some((1, true)), Some((2, false)))
            }),
            ("SortedSet tailSet(def)", |run, of| {
                part(run, of, Some((1, true)), None)
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.NavigableSet",
        is: &["SortedSet"],
        has: SET,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.TreeSet",
        is: &["AbstractSet", "NavigableSet"],
        makes: &[
            ("()", |run, of| sets::made(run, of, MapKind::Tree)),
            ("(Comparator)", |_, of| {
                Ok(Value::set(MapKind::Tree, by(&of[0])))
            }),
        ],
        has: &[("def clone()", |run, of| part(run, of, None, None))],
        ..Listed::PLAIN
    },
];

const MAP: &[(&str, Native)] = &[
    ("Map.Entry ceilingEntry(def)", |run, of| {
        Ok(or_null(near(run, of, true, true)?))
    }),
    ("def ceilingKey(def)", |run, of| {
        key_or_null(near(run, of, true, true)?)
    }),
    ("Map.Entry firstEntry()", |_, of| {
        Ok(or_null(edge(of, false)?))
    }),
    ("Map.Entry floorEntry(def)", |run, of| {
        Ok(or_null(near(run, of, false, true)?))
    }),
    ("def floorKey(def)", |run, of| {
        key_or_null(near(run, of, false, true)?)
    }),
    ("NavigableMap headMap(def,boolean)", |run, of| {
        part(run, of, None, Some((1, truth(of, 2)?)))
    }),
    ("Map.Entry higherEntry(def)", |run, of| {
        Ok(or_null(near(run, of, true, false)?))
    }),
    ("def higherKey(def)", |run, of| {
        key_or_null(near(run, of, true, false)?)
    }),
    ("Map.Entry lastEntry()", |_, of| {
        Ok(or_null(edge(of, true)?))
    }),
    ("Map.Entry lowerEntry(def)", |run, of| {
        Ok(or_null(near(run, of, false, false)?))
    }),
    ("def lowerKey(def)", |run, of| {
        key_or_null(near(run, of, false, false)?)
    }),
    ("NavigableSet navigableKeySet()", keys),
    ("Map.Entry pollFirstEntry()", |run, of| poll(run, of, false)),
    ("Map.Entry pollLastEntry()", |run, of| poll(run, of, true)),
    ("NavigableMap descendingMap()", descending),
    ("NavigableMap subMap(def,boolean,def,boolean)", |run, of| {
        part(run, of, Some((1, truth(of, 2)?)), Some((3, truth(of, 4)?)))
    }),
    ("NavigableMap tailMap(def,boolean)", |run, of| {
        part(run, of, Some((1, truth(of, 2)?)), None)
    }),
];

const SET: &[(&str, Native)] = &[
    ("def ceiling(def)", |run, of| {
        key_or_null(near(run, of, true, true)?)
    }),
    ("Iterator descendingIterator()", |_, of| {
        let mut items = super::given::items(of, 0)?;
        items.reverse();
        over(&Value::list(items))
    }),
    ("NavigableSet descendingSet()", descending),
    ("def floor(def)", |run, of| {
        key_or_null(near(run, of, false, true)?)
    }),
    ("NavigableSet headSet(def,boolean)", |run, of| {
        part(run, of, None, Some((1, truth(of, 2)?)))
    }),
    ("def higher(def)", |run, of| {
        key_or_null(near(run, of, true, false)?)
    }),
    ("def lower(def)", |run, of| {
        key_or_null(near(run, of, false, false)?)
    }),
    ("def pollFirst()", |run, of| {
        key_or_null(Some(poll(run, of, false)?))
    }),
    ("def pollLast()", |run, of| {
        key_or_null(Some(poll(run, of, true)?))
    }),
    ("NavigableSet subSet(def,boolean,def,boolean)", |run, of| {
        part(run, of, Some((1, truth(of, 2)?)), Some((3, truth(of, 4)?)))
    }),
    ("NavigableSet tailSet(def,boolean)", |run, of| {
        part(run, of, Some((1, truth(of, 2)?)), None)
    }),
];

fn none() -> Fault {
    plain("NoSuchElementException")
}

/// An empty map sorted by `order`.
fn by(order: &Value) -> Map {
    let mut map = Map::new(Kept::Sorted);
    map.by = Some(order.clone()).filter(|order| !order.is_null());
    map
}

fn comparator(_: &mut Run<'_>, of: &[Value]) -> Done {
    Ok(or_null(map_of(&of[0])?.borrow().by.clone()))
}

/// The entries of a map, or of a set as if it were one.
fn all(of: &Value) -> Result<Vec<Value>, Fault> {
    let is_map = matches!(of, Value::Object(object) if matches!(&**object, Object::Map(..)));
    if is_map {
        return Ok(entries(of));
    }
    let map = map_of(of)?.borrow();
    Ok(map
        .keys()
        .map(|key| super::entries::entry(key, &Value::Null))
        .collect())
}

fn key(of: &Value) -> Done {
    Ok(super::entries::pair(of)?.0)
}

fn key_or_null(of: Option<Value>) -> Done {
    match of {
        Some(entry) if !entry.is_null() => key(&entry),
        _ => Ok(Value::Null),
    }
}

fn edge(of: &[Value], is_last: bool) -> Result<Option<Value>, Fault> {
    let mut entries = all(&of[0])?.into_iter();
    Ok(if is_last {
        entries.next_back()
    } else {
        entries.next()
    })
}

/// Where the key at `argument` stands, and whether it is there.
fn rank(run: &mut Run<'_>, of: &[Value], argument: usize) -> Result<(usize, bool), Fault> {
    let map = map_of(&of[0])?.borrow();
    if map.is_empty() {
        return Ok((0, false));
    }
    let by = map.by.clone();
    map.rank(&of[argument], &mut |one, two| {
        run.order(by.as_ref(), one, two)
    })
}

/// The entry next to a key: after or before it, or the key's own with `or_same`.
fn near(
    run: &mut Run<'_>,
    of: &[Value],
    is_after: bool,
    or_same: bool,
) -> Result<Option<Value>, Fault> {
    let (at, is_there) = rank(run, of, 1)?;
    let at = match (is_after, is_there && or_same) {
        (_, true) => Some(at),
        (true, false) => Some(at + usize::from(is_there)),
        (false, false) => at.checked_sub(1),
    };
    Ok(at.and_then(|at| all(&of[0]).ok()?.into_iter().nth(at)))
}

fn poll(run: &mut Run<'_>, of: &[Value], is_last: bool) -> Done {
    let Some(entry) = edge(of, is_last)? else {
        return Ok(Value::Null);
    };
    run.map_remove(&of[0], &super::entries::pair(&entry)?.0)?;
    Ok(entry)
}

/// The part between two arguments, each with whether it belongs to the part.
///
/// Java's changes with the whole; this one is a copy.
fn part(
    run: &mut Run<'_>,
    of: &[Value],
    from: Option<(usize, bool)>,
    to: Option<(usize, bool)>,
) -> Done {
    let start = match from {
        Some((argument, is_in)) => {
            let (at, is_there) = rank(run, of, argument)?;
            at + usize::from(is_there && !is_in)
        }
        None => 0,
    };
    let len = map_of(&of[0])?.borrow().len();
    let stop = match to {
        Some((argument, is_in)) => {
            let (at, is_there) = rank(run, of, argument)?;
            at + usize::from(is_there && is_in)
        }
        None => len,
    };
    let by = map_of(&of[0])?.borrow().by.clone();
    kept(run, of, by, |at| (start..stop).contains(&at))
}

/// A copy with the entries at the places that `keeps`.
fn kept(run: &mut Run<'_>, of: &[Value], by: Option<Value>, keeps: impl Fn(usize) -> bool) -> Done {
    let mut map = Map::new(Kept::Sorted);
    map.by = by;
    let held: Vec<(Value, Value)> = {
        let whole = map_of(&of[0])?.borrow();
        whole
            .entries()
            .map(|entry| (entry.key.clone(), entry.value.clone()))
            .collect()
    };
    for (_, (key, value)) in held.into_iter().enumerate().filter(|(at, _)| keeps(*at)) {
        run.put_in(&mut map, key, value)?;
    }
    Ok(match super::given::object(of, 0)? {
        Object::Set(..) => Value::set(MapKind::Tree, map),
        _ => Value::map(MapKind::Tree, map),
    })
}

fn descending(run: &mut Run<'_>, of: &[Value]) -> Done {
    let by = map_of(&of[0])?.borrow().by.clone();
    let natural = || super::functions::order(crate::value::Order::Natural);
    let reversed = crate::value::Order::Reversed(by.unwrap_or_else(natural));
    kept(run, of, Some(super::functions::order(reversed)), |_| true)
}

fn keys(run: &mut Run<'_>, of: &[Value]) -> Done {
    let mut set = Map::new(Kept::Sorted);
    set.by.clone_from(&map_of(&of[0])?.borrow().by);
    for (key, _) in pairs(&of[0])? {
        run.put_in(&mut set, key, Value::Null)?;
    }
    Ok(Value::set(MapKind::Tree, set))
}
