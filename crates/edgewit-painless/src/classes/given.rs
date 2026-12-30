//! What a method got, as the types that its signature promises.

use std::{cell::RefCell, sync::Arc};

use super::Done;
use crate::{
    fault::{Fault, null},
    value::{Object, Value},
};

pub(super) fn int(of: &[Value], at: usize) -> Result<i32, Fault> {
    of.get(at).and_then(Value::as_int).ok_or_else(null)
}

pub(super) fn long(of: &[Value], at: usize) -> Result<i64, Fault> {
    of.get(at).and_then(Value::as_long).ok_or_else(null)
}

pub(super) fn double(of: &[Value], at: usize) -> Result<f64, Fault> {
    of.get(at).and_then(Value::as_double).ok_or_else(null)
}

pub(super) fn truth(of: &[Value], at: usize) -> Result<bool, Fault> {
    match of.get(at) {
        Some(Value::Bool(truth)) => Ok(*truth),
        _ => Err(null()),
    }
}

/// A text, or whatever else Java reads as a sequence of letters.
pub(super) fn text(of: &[Value], at: usize) -> Result<Arc<str>, Fault> {
    match of.get(at) {
        Some(Value::Text(text)) => Ok(text.clone()),
        Some(value @ Value::Object(object)) => match &**object {
            Object::Builder(_) => Ok(crate::value::show(value).into()),
            Object::Letters(text) => Ok(text.clone()),
            _ => Err(null()),
        },
        _ => Err(null()),
    }
}

/// A value, which must be there.
pub(super) fn value(of: &[Value], at: usize) -> Result<&Value, Fault> {
    of.get(at).filter(|value| !value.is_null()).ok_or_else(null)
}

pub(super) fn object(of: &[Value], at: usize) -> Result<&Object, Fault> {
    match of.get(at) {
        Some(Value::Object(object)) => Ok(object),
        _ => Err(null()),
    }
}

pub(super) fn builder(of: &[Value]) -> Result<&RefCell<String>, Fault> {
    match object(of, 0)? {
        Object::Builder(text) => Ok(text),
        _ => Err(null()),
    }
}

/// What a collection or an array holds.
pub(super) fn items(of: &[Value], at: usize) -> Result<Vec<Value>, Fault> {
    crate::value::items(value(of, at)?).ok_or_else(null)
}

/// The object that a method is called on.
pub(super) fn this(of: &[Value]) -> Done {
    of.first().cloned().ok_or_else(null)
}

pub(super) fn is(truth: bool) -> Value {
    Value::Bool(truth)
}

pub(super) fn nothing() -> Value {
    Value::Null
}

pub(super) fn count(of: usize) -> Value {
    crate::run::count(of)
}

pub(super) fn or_null(of: Option<Value>) -> Value {
    of.unwrap_or(Value::Null)
}
