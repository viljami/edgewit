//! `Optional` and the ones for numbers.

use super::{
    Done, Listed, Native,
    given::{is, nothing, object, this, value},
    iterables::holds,
};
use crate::{
    fault::{Fault, null, thrown},
    run::Run,
    value::{Object, Value},
};

/// An optional of `class` with `value`, or without one.
pub(super) fn of(class: &'static str, value: Option<Value>) -> Value {
    Value::object(Object::Optional(class, value))
}

fn held(of: &[Value]) -> Result<Option<&Value>, Fault> {
    match object(of, 0)? {
        Object::Optional(_, value) => Ok(value.as_ref()),
        _ => Err(null()),
    }
}

fn get(_: &mut Run<'_>, of: &[Value]) -> Done {
    let missing = || thrown("NoSuchElementException", "No value present");
    held(of)?.cloned().ok_or_else(missing)
}

fn if_present(run: &mut Run<'_>, of: &[Value]) -> Done {
    if let Some(value) = held(of)? {
        run.call(&of[1], vec![value.clone()])?;
    }
    Ok(nothing())
}

fn is_present(_: &mut Run<'_>, of: &[Value]) -> Done {
    Ok(is(held(of)?.is_some()))
}

fn or(_: &mut Run<'_>, of: &[Value]) -> Done {
    Ok(held(of)?.unwrap_or(&of[1]).clone())
}

fn or_get(run: &mut Run<'_>, of: &[Value]) -> Done {
    match held(of)? {
        Some(value) => Ok(value.clone()),
        None => run.call(&of[1], Vec::new()),
    }
}

fn or_throw(run: &mut Run<'_>, of: &[Value]) -> Done {
    if let Some(value) = held(of)? {
        return Ok(value.clone());
    }
    let error = run.call(&of[1], Vec::new())?;
    Err(Run::fault_of(&error).ok_or_else(null)?)
}

/// `Optional` for one type of number.
macro_rules! number {
    ($name:literal, $of:literal, $get:literal, $consumer:literal, $supplier:literal) => {
        Listed {
            name: concat!("java.util.", $name),
            has: &[
                (concat!("static ", $name, " empty()"), |_, _| {
                    Ok(of($name, None))
                }),
                (concat!("static ", $name, " of(", $of, ")"), |_, given| {
                    Ok(of($name, Some(given[0].clone())))
                }),
                (concat!($of, " ", $get, "()"), get),
                (concat!("void ifPresent(", $consumer, ")"), if_present),
                ("boolean isPresent()", is_present),
                (concat!($of, " orElse(", $of, ")"), or),
                (concat!($of, " orElseGet(", $supplier, ")"), or_get),
                (concat!($of, " orElseThrow(Supplier)"), or_throw),
            ],
            ..Listed::PLAIN
        }
    };
}

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.Optional",
        has: OPTIONAL,
        ..Listed::PLAIN
    },
    number!(
        "OptionalInt",
        "int",
        "getAsInt",
        "IntConsumer",
        "IntSupplier"
    ),
    number!(
        "OptionalLong",
        "long",
        "getAsLong",
        "LongConsumer",
        "LongSupplier"
    ),
    number!(
        "OptionalDouble",
        "double",
        "getAsDouble",
        "DoubleConsumer",
        "DoubleSupplier"
    ),
];

const OPTIONAL: &[(&str, Native)] = &[
    ("static Optional empty()", |_, _| Ok(of("Optional", None))),
    ("Optional filter(Predicate)", |run, given| {
        match held(given)? {
            Some(value) if !holds(run, &given[1], vec![value.clone()])? => Ok(of("Optional", None)),
            _ => this(given),
        }
    }),
    ("Optional flatMap(Function)", |run, given| {
        match held(given)? {
            Some(value) => run.call(&given[1], vec![value.clone()]),
            None => this(given),
        }
    }),
    ("def get()", get),
    ("void ifPresent(Consumer)", if_present),
    ("boolean isPresent()", is_present),
    ("Optional map(Function)", |run, given| match held(given)? {
        Some(value) => {
            let mapped = run.call(&given[1], vec![value.clone()])?;
            Ok(of("Optional", (!mapped.is_null()).then_some(mapped)))
        }
        None => this(given),
    }),
    ("static Optional of(def)", |_, given| {
        Ok(of("Optional", Some(value(given, 0)?.clone())))
    }),
    ("static Optional ofNullable(def)", |_, given| {
        Ok(of("Optional", value(given, 0).ok().cloned()))
    }),
    ("def orElse(def)", or),
    ("def orElseGet(Supplier)", or_get),
    ("def orElseThrow(Supplier)", or_throw),
];
