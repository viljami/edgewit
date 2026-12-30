//! `Collectors`: what becomes of the items of a stream.

use super::{
    Done, Listed, Native,
    given::{object, text, value},
    iterables::{add, holds},
    lists::extreme,
    maps::made,
    optionals,
    streams::{average, reduced, sum},
    strings::joined,
};
use crate::{
    fault::{Fault, null, thrown},
    map::{Kept, Map},
    run::{Run, access::map_of},
    value::{Collector, MapKind, Object, StreamKind, Value, show},
};

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.stream.Collector",
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.stream.Collectors",
        has: HAS,
        ..Listed::PLAIN
    },
];

fn new(of: Collector) -> Value {
    Value::object(Object::Collector(of))
}

fn some(of: &[Value], at: usize) -> Option<Value> {
    of.get(at).filter(|value| !value.is_null()).cloned()
}

const HAS: &[(&str, Native)] = &[
    (
        "static Collector averagingDouble(ToDoubleFunction)",
        averaging,
    ),
    ("static Collector averagingInt(ToIntFunction)", averaging),
    ("static Collector averagingLong(ToLongFunction)", averaging),
    (
        "static Collector collectingAndThen(Collector,Function)",
        |_, of| {
            Ok(new(Collector::Then(
                value(of, 0)?.clone(),
                value(of, 1)?.clone(),
            )))
        },
    ),
    ("static Collector counting()", |_, _| {
        Ok(new(Collector::Counting))
    }),
    ("static Collector groupingBy(Function)", |_, of| {
        Ok(new(Collector::Grouping(value(of, 0)?.clone(), None, None)))
    }),
    (
        "static Collector groupingBy(Function,Collector)",
        |_, of| {
            Ok(new(Collector::Grouping(
                value(of, 0)?.clone(),
                some(of, 1),
                None,
            )))
        },
    ),
    (
        "static Collector groupingBy(Function,Supplier,Collector)",
        |_, of| {
            Ok(new(Collector::Grouping(
                value(of, 0)?.clone(),
                some(of, 2),
                some(of, 1),
            )))
        },
    ),
    ("static Collector joining()", joining),
    ("static Collector joining(CharSequence)", joining),
    (
        "static Collector joining(CharSequence,CharSequence,CharSequence)",
        joining,
    ),
    ("static Collector mapping(Function,Collector)", |_, of| {
        Ok(new(Collector::Mapping(
            value(of, 0)?.clone(),
            value(of, 1)?.clone(),
        )))
    }),
    ("static Collector maxBy(Comparator)", |_, of| {
        Ok(new(Collector::Extreme(value(of, 0)?.clone(), 1)))
    }),
    ("static Collector minBy(Comparator)", |_, of| {
        Ok(new(Collector::Extreme(value(of, 0)?.clone(), -1)))
    }),
    ("static Collector partitioningBy(Predicate)", |_, of| {
        Ok(new(Collector::Partitioning(value(of, 0)?.clone(), None)))
    }),
    (
        "static Collector partitioningBy(Predicate,Collector)",
        |_, of| {
            Ok(new(Collector::Partitioning(
                value(of, 0)?.clone(),
                some(of, 1),
            )))
        },
    ),
    ("static Collector reducing(BinaryOperator)", |_, of| {
        Ok(new(Collector::Reducing(None, None, value(of, 0)?.clone())))
    }),
    ("static Collector reducing(def,BinaryOperator)", |_, of| {
        Ok(new(Collector::Reducing(
            Some(of[0].clone()),
            None,
            value(of, 1)?.clone(),
        )))
    }),
    (
        "static Collector reducing(def,Function,BinaryOperator)",
        |_, of| {
            Ok(new(Collector::Reducing(
                Some(of[0].clone()),
                some(of, 1),
                value(of, 2)?.clone(),
            )))
        },
    ),
    (
        "static Collector summingDouble(ToDoubleFunction)",
        |_, of| {
            Ok(new(Collector::Summing(
                StreamKind::Double,
                value(of, 0)?.clone(),
            )))
        },
    ),
    ("static Collector summingInt(ToIntFunction)", |_, of| {
        Ok(new(Collector::Summing(
            StreamKind::Int,
            value(of, 0)?.clone(),
        )))
    }),
    ("static Collector summingLong(ToLongFunction)", |_, of| {
        Ok(new(Collector::Summing(
            StreamKind::Long,
            value(of, 0)?.clone(),
        )))
    }),
    ("static Collector toCollection(Supplier)", |_, of| {
        Ok(new(Collector::To(value(of, 0)?.clone())))
    }),
    ("static Collector toList()", |_, _| Ok(new(Collector::List))),
    ("static Collector toMap(Function,Function)", map),
    (
        "static Collector toMap(Function,Function,BinaryOperator)",
        map,
    ),
    (
        "static Collector toMap(Function,Function,BinaryOperator,Supplier)",
        map,
    ),
    ("static Collector toSet()", |_, _| Ok(new(Collector::Set))),
];

fn averaging(_: &mut Run<'_>, of: &[Value]) -> Done {
    Ok(new(Collector::Averaging(value(of, 0)?.clone())))
}

fn joining(_: &mut Run<'_>, of: &[Value]) -> Done {
    let part = |at| {
        if of.len() > at {
            text(of, at)
        } else {
            Ok("".into())
        }
    };
    Ok(new(Collector::Joining([part(0)?, part(1)?, part(2)?])))
}

fn map(_: &mut Run<'_>, of: &[Value]) -> Done {
    Ok(new(Collector::Map(
        value(of, 0)?.clone(),
        value(of, 1)?.clone(),
        some(of, 2),
        some(of, 3),
    )))
}

/// Calls `with` for each item.
fn each(run: &mut Run<'_>, items: Vec<Value>, with: &Value) -> Result<Vec<Value>, Fault> {
    items
        .into_iter()
        .map(|item| run.call(with, vec![item]))
        .collect()
}

/// Puts `items` in what a function makes, or in a new collection.
fn into(run: &mut Run<'_>, items: Vec<Value>, to: Value) -> Done {
    for item in items {
        add(run, &to, item)?;
    }
    Ok(to)
}

/// What `collector` makes of `items`.
pub(super) fn collect(run: &mut Run<'_>, items: Vec<Value>, collector: &Value) -> Done {
    run.step()?;
    let Object::Collector(of) = object(std::slice::from_ref(collector), 0)? else {
        return Err(null());
    };
    match of {
        Collector::List => {
            run.grow(items.len() * size_of::<Value>())?;
            Ok(Value::list(items))
        }
        Collector::Set => {
            let set = Value::set(MapKind::Hash, Map::new(Kept::Hashed));
            into(run, items, set)
        }
        Collector::To(make) => {
            let to = run.call(make, Vec::new())?;
            into(run, items, to)
        }
        Collector::Joining([between, before, after]) => {
            let joined = joined(run, &items, between)?;
            run.fits(before.len() + joined.len() + after.len())?;
            Ok(Value::text(format!("{before}{joined}{after}")))
        }
        Collector::Counting => {
            Ok(crate::run::count(items.len()).number_as(crate::types::Num::Long))
        }
        Collector::Map(key, held, join, make) => {
            to_map(run, items, [key, held], [join.as_ref(), make.as_ref()])
        }
        Collector::Grouping(by, then, make) => {
            grouping(run, items, by, [then.as_ref(), make.as_ref()])
        }
        Collector::Partitioning(by, then) => {
            let (mut yes, mut no) = (Vec::new(), Vec::new());
            for item in items {
                let to = if holds(run, by, vec![item.clone()])? {
                    &mut yes
                } else {
                    &mut no
                };
                to.push(item);
            }
            let result = made(run, None, MapKind::Linked)?;
            for (part, items) in [(false, no), (true, yes)] {
                let items = part_of(run, items, then.as_ref())?;
                run.map_put(&result, Value::Bool(part), items)?;
            }
            Ok(result)
        }
        Collector::Mapping(with, then) => {
            let mapped = each(run, items, with)?;
            collect(run, mapped, then)
        }
        Collector::Then(first, with) => {
            let first = collect(run, items, first)?;
            run.call(with, vec![first])
        }
        Collector::Summing(kind, with) => sum(&each(run, items, with)?, *kind),
        Collector::Averaging(with) => {
            Ok(average(&each(run, items, with)?)?.unwrap_or(Value::Double(0.0)))
        }
        Collector::Reducing(start, with, join) => {
            let items = match with {
                Some(with) => each(run, items, with)?,
                None => items,
            };
            let is_optional = start.is_none();
            let sum = reduced(run, items, start.clone(), join)?;
            Ok(if is_optional {
                optionals::of("Optional", sum)
            } else {
                sum.unwrap_or(Value::Null)
            })
        }
        Collector::Extreme(by, sign) => {
            if items.is_empty() {
                return Ok(optionals::of("Optional", None));
            }
            let best = extreme(run, &[Value::list(items), by.clone()], *sign)?;
            Ok(optionals::of("Optional", Some(best)))
        }
    }
}

fn part_of(run: &mut Run<'_>, items: Vec<Value>, then: Option<&Value>) -> Done {
    match then {
        Some(then) => collect(run, items, then),
        None => Ok(Value::list(items)),
    }
}

/// The map that a function makes, or a new one.
fn new_map(run: &mut Run<'_>, make: Option<&Value>) -> Done {
    match make {
        Some(make) => run.call(make, Vec::new()),
        None => made(run, None, MapKind::Hash),
    }
}

fn to_map(
    run: &mut Run<'_>,
    items: Vec<Value>,
    [key, held]: [&Value; 2],
    [join, make]: [Option<&Value>; 2],
) -> Done {
    let map = new_map(run, make)?;
    for item in items {
        let key = run.call(key, vec![item.clone()])?;
        let mut held = run.call(held, vec![item])?;
        if held.is_null() {
            return Err(null());
        }
        if let Some(before) = run.map_find(&map, &key)? {
            let Some(join) = join else {
                let (key, before, held) = (show(&key), show(&before), show(&held));
                let why =
                    format!("Duplicate key {key} (attempted merging values {before} and {held})");
                return Err(thrown("IllegalStateException", why));
            };
            held = run.call(join, vec![before, held])?;
        }
        run.map_put(&map, key, held)?;
    }
    Ok(map)
}

fn grouping(
    run: &mut Run<'_>,
    items: Vec<Value>,
    by: &Value,
    [then, make]: [Option<&Value>; 2],
) -> Done {
    let result = new_map(run, make)?;
    for item in items {
        let key = run.call(by, vec![item.clone()])?;
        if key.is_null() {
            return Err(thrown(
                "NullPointerException",
                "element cannot be mapped to a null key",
            ));
        }
        let group = if let Some(group) = run.map_find(&result, &key)? {
            group
        } else {
            let group = Value::list(Vec::new());
            run.map_put(&result, key, group.clone())?;
            group
        };
        add(run, &group, item)?;
    }
    if then.is_some() {
        let groups = super::maps::pairs(&result)?;
        for (key, group) in groups {
            let items = crate::value::items(&group).unwrap_or_default();
            let collected = part_of(run, items, then)?;
            run.map_put(&result, key, collected)?;
        }
    }
    map_of(&result)?;
    Ok(result)
}
