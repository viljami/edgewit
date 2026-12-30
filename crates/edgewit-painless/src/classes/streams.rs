//! Streams. They hold their items, so each step runs over all of them before the next.

use super::{
    Done, Listed, Native,
    given::{int, is, items, long, nothing, object, value},
    iterables::{holds, over},
    lists::{extreme, sorted},
    optionals,
};
use crate::{
    fault::{Fault, null, plain, thrown},
    map::{Kept, Map},
    moving::Sum,
    run::Run,
    types::{Num, Type},
    value::{Object, StreamKind, Value},
};

fn stream(kind: StreamKind, items: Vec<Value>) -> Value {
    Value::object(Object::Stream(kind, items.into()))
}

pub(super) fn of(items: Vec<Value>) -> Value {
    stream(StreamKind::Any, items)
}

pub(super) fn ints(items: Vec<i32>) -> Value {
    stream(StreamKind::Int, items.into_iter().map(Value::Int).collect())
}

/// The items of a stream, which can be read once.
pub(super) fn taken(given: &[Value]) -> Result<Vec<Value>, Fault> {
    match object(given, 0)? {
        Object::Stream(_, items) => Ok(items.take()),
        _ => Err(null()),
    }
}

fn kind(given: &[Value]) -> Result<StreamKind, Fault> {
    match object(given, 0)? {
        Object::Stream(kind, _) => Ok(*kind),
        _ => Err(null()),
    }
}

fn number(kind: StreamKind) -> Option<Num> {
    match kind {
        StreamKind::Any => None,
        StreamKind::Int => Some(Num::Int),
        StreamKind::Long => Some(Num::Long),
        StreamKind::Double => Some(Num::Double),
    }
}

fn like(kind: StreamKind, of: &Value) -> Value {
    number(kind).map_or_else(|| of.clone(), |num| of.number_as(num))
}

/// An optional of the class that belongs to a stream.
fn optional(kind: StreamKind, value: Option<Value>) -> Done {
    if kind == StreamKind::Any && value.as_ref().is_some_and(Value::is_null) {
        return Err(null());
    }
    let class = match kind {
        StreamKind::Any => "Optional",
        StreamKind::Int => "OptionalInt",
        StreamKind::Long => "OptionalLong",
        StreamKind::Double => "OptionalDouble",
    };
    Ok(optionals::of(class, value))
}

/// Calls the function at `argument` for each item.
fn mapped(run: &mut Run<'_>, given: &[Value], to: StreamKind) -> Done {
    let mut items = Vec::new();
    for item in taken(given)? {
        run.grow(size_of::<Value>())?;
        let mapped = run.call(&given[1], vec![item])?;
        if to != StreamKind::Any && mapped.num().is_none() {
            return Err(null());
        }
        items.push(like(to, &mapped));
    }
    Ok(stream(to, items))
}

fn as_kind(given: &[Value], to: StreamKind) -> Done {
    let items = taken(given)?.iter().map(|item| like(to, item)).collect();
    Ok(stream(to, items))
}

fn flat(run: &mut Run<'_>, given: &[Value], to: StreamKind) -> Done {
    let mut items = Vec::new();
    for item in taken(given)? {
        let part = run.call(&given[1], vec![item])?;
        if !part.is_null() {
            let part = taken(&[part])?;
            run.grow(part.len() * size_of::<Value>())?;
            items.extend(part);
        }
    }
    Ok(stream(to, items))
}

/// Whether an item gives `wanted`; the rest is not looked at.
fn has(run: &mut Run<'_>, given: &[Value], wanted: bool) -> Result<bool, Fault> {
    for item in taken(given)? {
        if holds(run, &given[1], vec![item])? == wanted {
            return Ok(true);
        }
    }
    Ok(false)
}

fn for_each(run: &mut Run<'_>, given: &[Value]) -> Done {
    for item in taken(given)? {
        run.call(&given[1], vec![item])?;
    }
    Ok(nothing())
}

/// What `items` are when each is joined with the next, or nothing if there are none.
pub(super) fn reduced(
    run: &mut Run<'_>,
    items: Vec<Value>,
    start: Option<Value>,
    with: &Value,
) -> Result<Option<Value>, Fault> {
    let mut items = items.into_iter();
    let Some(mut sum) = start.or_else(|| items.next()) else {
        return Ok(None);
    };
    for item in items {
        sum = run.call(with, vec![sum, item])?;
    }
    Ok(Some(sum))
}

pub(super) fn sum(items: &[Value], kind: StreamKind) -> Result<Value, Fault> {
    if kind == StreamKind::Double {
        let mut sum = Sum::default();
        for item in items {
            sum.add(item.as_double().ok_or_else(null)?);
        }
        return Ok(Value::Double(sum.total()));
    }
    let mut sum = 0_i64;
    for item in items {
        sum = sum.wrapping_add(item.as_long().ok_or_else(null)?);
    }
    Ok(like(kind, &Value::Long(sum)))
}

pub(super) fn average(items: &[Value]) -> Result<Option<Value>, Fault> {
    if items.is_empty() {
        return Ok(None);
    }
    let whole = items
        .iter()
        .all(|item| !matches!(item, Value::Double(_) | Value::Float(_)));
    let kind = if whole {
        StreamKind::Long
    } else {
        StreamKind::Double
    };
    let sum = sum(items, kind)?.as_double().ok_or_else(null)?;
    let count = crate::run::count(items.len())
        .as_double()
        .ok_or_else(null)?;
    Ok(Some(Value::Double(sum / count)))
}

fn cut(given: &[Value]) -> Result<usize, Fault> {
    let at = long(given, 1)?;
    usize::try_from(at).map_err(|_| thrown("IllegalArgumentException", at.to_string()))
}

fn distinct(run: &mut Run<'_>, given: &[Value]) -> Done {
    let mut seen = Map::new(Kept::Linked);
    for item in taken(given)? {
        run.put_in(&mut seen, item, Value::Null)?;
    }
    Ok(stream(kind(given)?, seen.keys().cloned().collect()))
}

/// What every stream does.
const ALL: &[(&str, Native)] = &[
    ("void close()", |_, _| Ok(nothing())),
    ("long count()", |_, of| {
        Ok(crate::run::count(taken(of)?.len()).number_as(Num::Long))
    }),
    ("boolean isParallel()", |_, _| Ok(is(false))),
    ("Iterator iterator()", |_, of| {
        over(&Value::list(taken(of)?))
    }),
];

/// The methods of one kind of stream, whose functions have names of their own.
macro_rules! stream {
    (
        $name:literal, $kind:expr, $item:expr, $optional:expr, $predicate:expr,
        $consumer:expr, $mapper:expr, $function:expr, $operator:expr, $array:expr
        $(, $more:expr)*
    ) => {
        Listed {
            name: concat!("java.util.stream.", $name),
            is: &["BaseStream", "Object"],
            has: &[
                (concat!("boolean allMatch(", $predicate, ")"), |run, of| Ok(is(!has(run, of, false)?))),
                (concat!("boolean anyMatch(", $predicate, ")"), |run, of| Ok(is(has(run, of, true)?))),
                (concat!("boolean noneMatch(", $predicate, ")"), |run, of| Ok(is(!has(run, of, true)?))),
                (concat!("static ", $name, " concat(", $name, ",", $name, ")"), |_, of| {
                    let mut items = taken(of)?;
                    items.extend(taken(&of[1..])?);
                    Ok(stream($kind, items))
                }),
                (concat!($name, " distinct()"), distinct),
                (concat!("static ", $name, " empty()"), |_, _| Ok(stream($kind, Vec::new()))),
                (concat!($name, " filter(", $predicate, ")"), |run, of| {
                    let mut kept = Vec::new();
                    for item in taken(of)? {
                        if holds(run, &of[1], vec![item.clone()])? {
                            kept.push(item);
                        }
                    }
                    Ok(stream($kind, kept))
                }),
                (concat!($optional, " findAny()"), |_, of| optional($kind, taken(of)?.into_iter().next())),
                (concat!($optional, " findFirst()"), |_, of| optional($kind, taken(of)?.into_iter().next())),
                (concat!($name, " flatMap(", $function, ")"), |run, of| flat(run, of, $kind)),
                (concat!("void forEach(", $consumer, ")"), for_each),
                (concat!("void forEachOrdered(", $consumer, ")"), for_each),
                (concat!($name, " limit(long)"), |_, of| {
                    let mut items = taken(of)?;
                    items.truncate(cut(of)?);
                    Ok(stream($kind, items))
                }),
                (concat!($name, " map(", $mapper, ")"), |run, of| mapped(run, of, $kind)),
                (concat!("static ", $name, " of(", $array, ")"), |_, of| {
                    Ok(stream($kind, items(of, 0)?))
                }),
                (concat!($name, " peek(", $consumer, ")"), |run, of| {
                    let items = taken(of)?;
                    for item in &items {
                        run.call(&of[1], vec![item.clone()])?;
                    }
                    Ok(stream($kind, items))
                }),
                (concat!($optional, " reduce(", $operator, ")"), |run, of| {
                    let items = taken(of)?;
                    optional($kind, reduced(run, items, None, &of[1])?)
                }),
                (concat!($item, " reduce(", $item, ",", $operator, ")"), |run, of| {
                    let items = taken(of)?;
                    let sum = reduced(run, items, Some(of[1].clone()), &of[2])?;
                    Ok(sum.unwrap_or(Value::Null))
                }),
                (concat!($name, " skip(long)"), |_, of| {
                    let items = taken(of)?.into_iter().skip(cut(of)?).collect();
                    Ok(stream($kind, items))
                }),
                (concat!($name, " sorted()"), |run, of| {
                    let items = taken(of)?;
                    Ok(stream($kind, sorted(run, items, None)?))
                }),
                (concat!($name, " sequential()"), super::boxed::SAME),
                (concat!($name, " unordered()"), super::boxed::SAME),
                (concat!($item, "[] toArray()"), |_, of| {
                    let class = number($kind).map_or(Type::Def, Type::Num);
                    Ok(Value::array(class, taken(of)?))
                }),
                $($more,)*
            ],
            ..Listed::PLAIN
        }
    };
}

/// What only streams of numbers do.
macro_rules! numbers {
    ($name:literal, $kind:expr, $item:literal, $optional:literal, $function:literal,
        $array:literal, $collector:literal $(, $more:expr)*) => {
        stream!(
            $name, $kind, $item, $optional, concat!($array, "Predicate"), concat!($array, "Consumer"),
            concat!($array, "UnaryOperator"), $function, concat!($array, "BinaryOperator"), concat!($item, "[]"),
            ("OptionalDouble average()", |_, of| {
                Ok(optionals::of("OptionalDouble", average(&taken(of)?)?))
            }),
            ("Stream boxed()", |_, of| as_kind(of, StreamKind::Any)),
            (concat!("def collect(Supplier,", $collector, ",BiConsumer)"), collect),
            ("Stream mapToObj(def)", |run, of| mapped(run, of, StreamKind::Any)),
            (concat!($optional, " max()"), |run, of| best(run, of, 1)),
            (concat!($optional, " min()"), |run, of| best(run, of, -1)),
            (concat!($item, " sum()"), |_, of| sum(&taken(of)?, $kind))
            $(, $more)*
        )
    };
}

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.stream.BaseStream",
        has: ALL,
        ..Listed::PLAIN
    },
    stream!(
        "Stream",
        StreamKind::Any,
        "def",
        "Optional",
        "Predicate",
        "Consumer",
        "Function",
        "Function",
        "BinaryOperator",
        "def[]",
        ("def collect(Collector)", |run, of| {
            let items = taken(of)?;
            super::collectors::collect(run, items, value(of, 1)?)
        }),
        ("def collect(Supplier,BiConsumer,BiConsumer)", collect),
        ("DoubleStream flatMapToDouble(Function)", |run, of| flat(
            run,
            of,
            StreamKind::Double
        )),
        ("IntStream flatMapToInt(Function)", |run, of| flat(
            run,
            of,
            StreamKind::Int
        )),
        ("LongStream flatMapToLong(Function)", |run, of| flat(
            run,
            of,
            StreamKind::Long
        )),
        ("DoubleStream mapToDouble(ToDoubleFunction)", |run, of| {
            mapped(run, of, StreamKind::Double)
        }),
        ("IntStream mapToInt(ToIntFunction)", |run, of| mapped(
            run,
            of,
            StreamKind::Int
        )),
        ("LongStream mapToLong(ToLongFunction)", |run, of| mapped(
            run,
            of,
            StreamKind::Long
        )),
        ("Optional max(Comparator)", |run, of| best(run, of, 1)),
        ("Optional min(Comparator)", |run, of| best(run, of, -1)),
        ("def reduce(def,BiFunction,BinaryOperator)", |run, of| {
            let items = taken(of)?;
            Ok(reduced(run, items, Some(of[1].clone()), &of[2])?.unwrap_or(Value::Null))
        }),
        ("Stream sorted(Comparator)", |run, of| {
            let items = taken(of)?;
            Ok(stream(
                StreamKind::Any,
                sorted(run, items, Some(value(of, 1)?))?,
            ))
        }),
        ("def[] toArray(IntFunction)", |run, of| {
            let items = taken(of)?;
            let array = run.call(&of[1], vec![crate::run::count(items.len())])?;
            let Object::Array(class, _) = object(std::slice::from_ref(&array), 0)? else {
                return Err(null());
            };
            if items
                .iter()
                .any(|item| !item.is_null() && !crate::run::is_a(item, class))
            {
                return Err(plain("ArrayStoreException"));
            }
            Ok(Value::array(class.clone(), items))
        })
    ),
    numbers!(
        "IntStream",
        StreamKind::Int,
        "int",
        "OptionalInt",
        "IntFunction",
        "Int",
        "ObjIntConsumer",
        ("DoubleStream asDoubleStream()", |_, of| as_kind(
            of,
            StreamKind::Double
        )),
        ("LongStream asLongStream()", |_, of| as_kind(
            of,
            StreamKind::Long
        )),
        (
            "DoubleStream mapToDouble(IntToDoubleFunction)",
            |run, of| { mapped(run, of, StreamKind::Double) }
        ),
        ("LongStream mapToLong(IntToLongFunction)", |run, of| mapped(
            run,
            of,
            StreamKind::Long
        )),
        ("static IntStream range(int,int)", |run, of| {
            let range = i64::from(int(of, 0)?)..i64::from(int(of, 1)?);
            counted(run, range, StreamKind::Int)
        }),
        ("static IntStream rangeClosed(int,int)", |run, of| {
            let range = i64::from(int(of, 0)?)..i64::from(int(of, 1)?) + 1;
            counted(run, range, StreamKind::Int)
        })
    ),
    numbers!(
        "LongStream",
        StreamKind::Long,
        "long",
        "OptionalLong",
        "LongFunction",
        "Long",
        "ObjLongConsumer",
        ("DoubleStream asDoubleStream()", |_, of| as_kind(
            of,
            StreamKind::Double
        )),
        (
            "DoubleStream mapToDouble(LongToDoubleFunction)",
            |run, of| { mapped(run, of, StreamKind::Double) }
        ),
        ("IntStream mapToInt(LongToIntFunction)", |run, of| mapped(
            run,
            of,
            StreamKind::Int
        )),
        ("static LongStream range(long,long)", |run, of| {
            counted(run, long(of, 0)?..long(of, 1)?, StreamKind::Long)
        }),
        ("static LongStream rangeClosed(long,long)", |run, of| {
            counted(
                run,
                long(of, 0)?..long(of, 1)?.saturating_add(1),
                StreamKind::Long,
            )
        })
    ),
    numbers!(
        "DoubleStream",
        StreamKind::Double,
        "double",
        "OptionalDouble",
        "DoubleFunction",
        "Double",
        "ObjDoubleConsumer",
        ("IntStream mapToInt(DoubleToIntFunction)", |run, of| mapped(
            run,
            of,
            StreamKind::Int
        )),
        ("LongStream mapToLong(DoubleToLongFunction)", |run, of| {
            mapped(run, of, StreamKind::Long)
        })
    ),
];

fn counted(run: &mut Run<'_>, range: std::ops::Range<i64>, kind: StreamKind) -> Done {
    let count = usize::try_from(range.end.saturating_sub(range.start)).unwrap_or(0);
    run.grow(count.saturating_mul(size_of::<Value>()))?;
    Ok(stream(
        kind,
        range.map(|at| like(kind, &Value::Long(at))).collect(),
    ))
}

/// The greatest or the least item.
fn best(run: &mut Run<'_>, given: &[Value], sign: i32) -> Done {
    let kind = kind(given)?;
    let items = taken(given)?;
    if items.is_empty() {
        return optional(kind, None);
    }
    let mut arguments = vec![Value::list(items)];
    arguments.extend(given.get(1).cloned());
    let best = extreme(run, &arguments, sign)?;
    optional(kind, Some(best))
}

/// `collect(() -> [], (all, item) -> …, (one, two) -> …)`: nothing is run at once, so nothing is joined.
fn collect(run: &mut Run<'_>, given: &[Value]) -> Done {
    let items = taken(given)?;
    let result = run.call(&given[1], Vec::new())?;
    for item in items {
        run.call(&given[2], vec![result.clone(), item])?;
    }
    Ok(result)
}
