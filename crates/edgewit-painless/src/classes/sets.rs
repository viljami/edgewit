//! Sets without an order of their own.

use super::{
    Done, Listed, Native,
    given::{is, items},
    iterables::under,
};
use crate::{
    map::{Kept, Map},
    run::Run,
    value::{MapKind, Object, Value},
};

/// A new set of `kind` with the items of `from`, if there is one.
pub(super) fn made(run: &mut Run<'_>, from: &[Value], kind: MapKind) -> Done {
    let items = if from.is_empty() {
        Vec::new()
    } else {
        items(from, 0)?
    };
    let mut map = match kind {
        MapKind::Linked => Map::new(Kept::Linked),
        MapKind::Tree => Map::new(Kept::Sorted),
        MapKind::Hash | MapKind::Fixed | MapKind::Shown if from.is_empty() => {
            Map::new(Kept::Hashed)
        }
        // Java makes a set for at least 16 items.
        MapKind::Hash | MapKind::Fixed | MapKind::Shown => {
            Map::for_items(Kept::Hashed, items.len().max(12))
        }
    };
    for item in items {
        run.put_in(&mut map, item, Value::Null)?;
    }
    Ok(Value::set(kind, map))
}

pub(super) const COPY: (&str, Native) = ("def clone()", |run, of| {
    let kind = match super::given::object(of, 0)? {
        Object::Set(kind, _) => *kind,
        _ => MapKind::Hash,
    };
    made(run, of, kind)
});

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.Set",
        is: &["Collection"],
        has: &[("boolean remove(def)", |run, of| {
            let map = under(&of[0]);
            let is_there = super::iterables::contains(run, &of[0], &of[1])?;
            let key = match &of[1] {
                Value::Object(object) => match &**object {
                    Object::Entry(key, ..)
                        if !matches!(super::given::object(of, 0)?, Object::Set(..)) =>
                    {
                        key.clone()
                    }
                    _ => of[1].clone(),
                },
                _ => of[1].clone(),
            };
            crate::run::access::changing(&map)?;
            if is_there {
                run.map_remove(&map, &key)?;
            }
            Ok(is(is_there))
        })],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.AbstractSet",
        is: &["AbstractCollection", "Set"],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.HashSet",
        is: &["AbstractSet"],
        makes: &[
            ("()", |run, of| made(run, of, MapKind::Hash)),
            ("(Collection)", |run, of| made(run, of, MapKind::Hash)),
        ],
        has: &[COPY],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.LinkedHashSet",
        is: &["HashSet"],
        makes: &[
            ("()", |run, of| made(run, of, MapKind::Linked)),
            ("(Collection)", |run, of| made(run, of, MapKind::Linked)),
        ],
        ..Listed::PLAIN
    },
];
