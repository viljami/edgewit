//! PPL's functions of lists (ADR 0415): `array`, `split` and `mvappend` make them, the others read them. Those given an
//! expression for each value are in [`lambda`](super::lambda).
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/functions/collection/>

use std::{cmp::Ordering, collections::HashSet};

use serde_json::Value;

use super::{
    bind::Bound,
    eval::Bad,
    signature::{Function, Gives},
    value::Val,
    words,
};
use crate::sql::kind::Kind;

const LIST: &str = "{[ARRAY]}";
const JOIN: &str = "{[ARRAY,STRING]|[ARRAY,STRING,STRING]}";
const PLACES: &str = "{[ARRAY,WHOLE]|[ARRAY,WHOLE,WHOLE]}";
const PAIRS: &str = "{[ARRAY,ARRAY]|[ARRAY,ARRAY,STRING]}";

pub const FUNCTIONS: &[Function] = &[
    Function::new(&["array_length"], LIST, Gives::Integer, |_, args| {
        Ok(whole(args[0].items().len()))
    }),
    Function::new(
        &["split"],
        "{[STRING,STRING]}",
        Gives::Texts,
        |context, args| {
            let (text, mark) = (args[0].text(), args[1].text());
            let parts: Vec<Value> = if text.is_empty() {
                Vec::new()
            } else if mark.is_empty() {
                let letters = text.chars().filter(|letter| *letter != '\n');
                letters.map(|letter| letter.to_string().into()).collect()
            } else {
                text.split(&mark).map(Value::from).collect()
            };
            context.room(parts.len() * size_of::<Value>())?;
            Ok(parts.into())
        },
    ),
    Function::new(&["mvjoin"], JOIN, Gives::Text, |context, args| {
        let mark = args[1].text();
        let nothing = args.get(2).map(Val::text);
        let texts = args[0].items().iter().filter_map(|item| match item {
            Value::Null => nothing.clone(),
            item => Some(written(item)),
        });
        let texts: Vec<String> = texts.collect();
        context.room(texts.len().saturating_mul(mark.len()))?;
        Ok(texts.join(&mark).into())
    }),
    Function::new(&["mvdedup"], LIST, Gives::Argument, |_, args| {
        let mut seen = HashSet::new();
        let items = args[0].items().iter();
        let firsts = items.filter(|item| seen.insert(item.to_string()));
        Ok(firsts.cloned().collect::<Vec<_>>().into())
    }),
    Function::new(
        &["mvfind"],
        "{[ARRAY,STRING]}",
        Gives::Integer,
        |_, args| {
            let regex = words::regex(&args[1].text())?;
            let mut items = args[0].items().iter();
            let place = items.position(|item| !item.is_null() && regex.matches(&written(item)));
            Ok(place.map_or(Val::Null, whole))
        },
    ),
    Function::new(&["mvindex"], PLACES, Gives::Element, |_, args| {
        let items = args[0].items();
        let place = |at: usize| from_end(items.len(), args[at].whole().unwrap_or_default());
        let from = place(1);
        if args.len() == 2 {
            let item = usize::try_from(from).ok().and_then(|at| items.get(at));
            return Ok(Val::read(
                &Kind::Undefined,
                item.cloned().unwrap_or_default(),
            ));
        }
        let to = place(2).saturating_add(1);
        if to < from {
            return Err(Bad::illegal(format!("fromIndex({from}) > toIndex({to})")));
        }
        let range = usize::try_from(from).ok().zip(usize::try_from(to).ok());
        let part = range.and_then(|(from, to)| items.get(from..to));
        Ok(part.unwrap_or_default().to_vec().into())
    }),
    Function::new(&["mvzip"], PAIRS, Gives::Texts, |context, args| {
        let mark = args.get(2).map_or_else(|| ",".to_owned(), Val::text);
        let (left, right) = (args[0].items(), args[1].items());
        context.room(left.len().min(right.len()).saturating_mul(mark.len()))?;
        let text = |item: &Value| {
            if item.is_null() {
                String::new()
            } else {
                written(item)
            }
        };
        let pairs = left.iter().zip(right);
        let pairs = pairs.map(|(left, right)| [text(left), text(right)].join(&mark).into());
        Ok(pairs.collect::<Vec<Value>>().into())
    }),
    Function::new(&["max"], "{[ANY...],[]}", Gives::Largest, |_, args| {
        let values = args.iter().filter(|value| !value.is_null());
        Ok(values
            .max_by(|a, b| mixed(a, b))
            .cloned()
            .unwrap_or(Val::Null))
    })
    .with_nulls(),
    Function::new(&["min"], "{[ANY...],[]}", Gives::Least, |_, args| {
        let values = args.iter().filter(|value| !value.is_null());
        Ok(values
            .min_by(|a, b| mixed(a, b))
            .cloned()
            .unwrap_or(Val::Null))
    })
    .with_nulls(),
];

fn whole(number: usize) -> Val {
    i64::try_from(number).unwrap_or(i64::MAX).into()
}

/// The place `at` of a list of `length` values, a negative one counted from the end.
fn from_end(length: usize, at: i64) -> i64 {
    if at < 0 {
        at.saturating_add(i64::try_from(length).unwrap_or(i64::MAX))
    } else {
        at
    }
}

/// How two values of any types compare: a number is less than anything else, and what is no number is compared as text.
fn mixed(left: &Val, right: &Val) -> Ordering {
    match (left.number(), right.number()) {
        (Some(_), Some(_)) => left.compare(right).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => left.java_text().cmp(&right.java_text()),
    }
}

/// A value of a list as Java writes it.
fn written(item: &Value) -> String {
    Val::read(&Kind::Undefined, item.clone()).java_text()
}

/// The list of `args`, of the type that `list` has.
pub fn made(list: &Bound, args: Vec<Val>) -> Val {
    let kind = list.kind.element();
    let item = |value: Val| match value {
        Val::Null => Value::Null,
        value if kind.is_string() => value.java_text().into(),
        value => value.shown(&kind),
    };
    args.into_iter().map(item).collect::<Vec<_>>().into()
}

/// The values of `args`, those of a list one by one, without what is `NULL`; `NULL` for none.
pub fn appended(list: &Bound, args: Vec<Val>) -> Val {
    let kind = list.kind.element();
    let mut items = Vec::new();
    for arg in args {
        match arg {
            Val::Other(Value::Array(values)) => {
                let values = values.into_iter().filter(|value| !value.is_null());
                items.extend(values.map(|value| Val::read(&Kind::Undefined, value).shown(&kind)));
            }
            Val::Null => {}
            value => items.push(value.shown(&kind)),
        }
    }
    if items.is_empty() {
        Val::Null
    } else {
        items.into()
    }
}

#[cfg(test)]
mod tests;
