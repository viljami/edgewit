//! The functions of a list that are given an expression for its values (ADR 0415): `transform(l, x -> x + 1)`. The
//! expression reads the value by the name of its parameter, and every field of the row.

use serde_json::Value;

use super::{
    bind::Bound,
    eval::{Bad, Context},
    value::Val,
};
use crate::sql::memory::{self, Kept};

/// What is done with what the expression gives for each value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// A list of it.
    Transform,
    /// A list of the values that meet it.
    Filter,
    /// Whether one value meets it.
    Exists,
    /// Whether all do.
    Forall,
}

/// `transform`, `filter`, `exists` or `forall`.
#[derive(Debug, Clone)]
pub struct Each {
    pub how: How,
    pub list: Bound,
    /// The names of the value and of its place.
    pub names: Vec<String>,
    pub body: Bound,
    /// The fields of the row that the expression reads. Where one is `NULL`, so is the whole.
    pub read: Vec<String>,
}

/// `reduce(l, base, (acc, x) -> merge, acc -> last)`.
#[derive(Debug, Clone)]
pub struct Reduce {
    pub list: Bound,
    pub base: Bound,
    /// The names of what came out so far and of the value.
    pub names: [String; 2],
    pub merge: Bound,
    pub last: Option<(String, Bound)>,
}

/// What a name stands for in the expression.
type Named<'a> = (&'a str, &'a Value);

/// The value of `body` where `named` stand for the first field of their name.
fn with(
    body: &Bound,
    named: &[Named],
    context: &Context,
    field: &dyn Fn(&str) -> Value,
) -> Result<Val, Bad> {
    memory::check(context.dialect)?;
    body.value(context, &|name| {
        let own = named.iter().find(|(own, _)| *own == name);
        own.map_or_else(|| field(name), |(_, value)| (*value).clone())
    })
}

/// The values of `list`, `None` for `NULL`.
fn items(
    list: &Bound,
    context: &Context,
    field: &dyn Fn(&str) -> Value,
) -> Result<Option<Vec<Value>>, Bad> {
    Ok(match list.value(context, field)? {
        Val::Other(Value::Array(items)) => Some(items),
        _ => None,
    })
}

impl Each {
    pub fn value(&self, context: &Context, field: &dyn Fn(&str) -> Value) -> Result<Val, Bad> {
        let Some(items) = items(&self.list, context, field)? else {
            return Ok(Val::Null);
        };
        if self.read.iter().any(|name| field(name).is_null()) {
            return Ok(Val::Null);
        }
        let mut kept = Kept::default();
        let mut found = Vec::new();
        for (at, item) in items.into_iter().enumerate() {
            let at = Value::from(at);
            let named: Vec<Named> = self
                .names
                .iter()
                .map(String::as_str)
                .zip([&item, &at])
                .collect();
            let value = with(&self.body, &named, context, field)?;
            let is_met = value == Val::Bool(true);
            match self.how {
                How::Transform => {
                    kept.grew(
                        value.size() + size_of::<Value>(),
                        "transform",
                        context.dialect,
                    )?;
                    found.push(value.shown(&self.body.kind));
                }
                How::Filter if is_met => found.push(item),
                How::Exists if is_met => return Ok(true.into()),
                How::Forall if !is_met => return Ok(false.into()),
                _ => {}
            }
        }
        Ok(match self.how {
            How::Transform | How::Filter => found.into(),
            How::Exists => false.into(),
            How::Forall => true.into(),
        })
    }
}

impl Reduce {
    pub fn value(&self, context: &Context, field: &dyn Fn(&str) -> Value) -> Result<Val, Bad> {
        let Some(items) = items(&self.list, context, field)? else {
            return Ok(Val::Null);
        };
        let mut base = self.base.value(context, field)?.shown(&self.merge.kind);
        for item in &items {
            let named = [(self.names[0].as_str(), &base), (&self.names[1], item)];
            let value = with(&self.merge, &named, context, field)?;
            context.room(value.size())?;
            base = value.shown(&self.merge.kind);
        }
        match &self.last {
            Some((name, last)) => with(last, &[(name, &base)], context, field),
            None => Ok(Val::read(&self.merge.kind, base)),
        }
    }
}

#[cfg(test)]
mod tests;
