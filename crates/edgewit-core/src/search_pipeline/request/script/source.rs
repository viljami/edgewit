//! `ctx._source`: ten of the options of a search, which a script reads and sets with the types that OpenSearch has for them.

use std::{cell::RefCell, rc::Rc};

use edgewit_painless::{
    classes::Done,
    fault::{Fault, thrown},
    value::{Lookup, Value, class_of, wrong_class},
};
use serde_json::{Map, Value as Json};

/// The body of the search.
#[derive(Debug)]
pub(super) struct Source(pub(super) Rc<RefCell<Map<String, Json>>>);

/// Counts all hits, and counts none.
const ALL: i32 = i32::MAX;
const NONE: i32 = -1;

/// The type of an option.
#[derive(Clone, Copy)]
enum Kind {
    Int,
    Float,
    /// A flag that OpenSearch may keep as `null`.
    Maybe,
    Flag,
}

impl Kind {
    fn of(key: &str) -> Result<Self, Fault> {
        Ok(match key {
            "from" | "size" | "track_total_hits" | "terminate_after" => Self::Int,
            "min_score" => Self::Float,
            "explain" | "version" | "seq_no_primary_term" => Self::Maybe,
            "track_scores" | "profile" => Self::Flag,
            _ => {
                let why = format!("Unsupported key: {key}");
                return Err(thrown("SearchRequestMapProcessingException", why));
            }
        })
    }

    /// What is thrown for `null` in place of a value.
    fn missing(self) -> Fault {
        let method = match self {
            Self::Int => "Integer.intValue",
            Self::Float => "Float.floatValue",
            Self::Maybe | Self::Flag => "Boolean.booleanValue",
        };
        let why = format!("Cannot invoke \"java.lang.{method}()\" because \"value\" is null");
        thrown("NullPointerException", why)
    }
}

impl Lookup for Source {
    fn class(&self) -> &'static str {
        "org.opensearch.search.pipeline.common.SearchRequestMap"
    }

    fn get(&self, key: &str) -> Done {
        let kind = Kind::of(key)?;
        let body = self.0.borrow();
        let given = body.get(key).filter(|given| !given.is_null());
        Ok(match (kind, given) {
            (Kind::Int, given) => match (key, given) {
                ("track_total_hits", None) => Value::Null,
                ("track_total_hits", Some(Json::Bool(all))) => {
                    Value::Int(if *all { ALL } else { NONE })
                }
                ("terminate_after", None) => Value::Int(0),
                (_, given) => Value::Int(given.and_then(whole).unwrap_or(-1)),
            },
            (Kind::Float, given) => given.and_then(float).map_or(Value::Null, Value::Float),
            (Kind::Maybe, None) => Value::Null,
            (Kind::Maybe | Kind::Flag, given) => Value::Bool(given.is_some_and(flag)),
        })
    }

    fn has(&self, key: &str) -> bool {
        self.get(key).is_ok_and(|value| !value.is_null())
    }

    fn find(&self, key: &Value) -> Done {
        match key {
            Value::Text(key) => self.get(key),
            _ => Err(thrown("IllegalArgumentException", "key must be a String")),
        }
    }

    fn holds(&self, key: &Value) -> Result<bool, Fault> {
        self.find(key).map(|value| !value.is_null())
    }

    fn put(&self, key: &Value, value: &Value) -> Option<Done> {
        Some(self.set(key, value))
    }

    fn own(&self, method: &str) -> Option<Done> {
        if method == "isEmpty" {
            return Some(Ok(Value::Bool(false)));
        }
        super::refused(method)
    }
}

impl Source {
    /// Sets the option `key` to `value`, and gives what it was.
    fn set(&self, key: &Value, value: &Value) -> Done {
        if !matches!(key, Value::Text(_) | Value::Null) {
            return Err(wrong_class(&class_of(key), "java.lang.String"));
        }
        let before = self.find(key)?;
        let Value::Text(key) = key else {
            return Ok(before);
        };
        let given = json(key, value)?;
        let mut body = self.0.borrow_mut();
        match given {
            Json::Null => body.remove(&**key),
            given => body.insert(key.to_string(), given),
        };
        Ok(before)
    }
}

/// `value` as a search has it for the option `key`; `null` for what is the same as no option.
fn json(key: &str, value: &Value) -> Result<Json, Fault> {
    let kind = Kind::of(key)?;
    let to = match (kind, value) {
        (Kind::Maybe, Value::Null) => return Ok(Json::Null),
        (_, Value::Null) => return Err(kind.missing()),
        (Kind::Int, Value::Int(number)) => return number_of(key, *number),
        (Kind::Float, Value::Float(number)) => {
            // JSON has no infinity, and no score is as high as something that is not a number.
            let least = if number.is_nan() {
                f32::INFINITY
            } else {
                *number
            };
            let least = f64::from(least).clamp(-f64::MAX, f64::MAX);
            return Ok(Json::from(least));
        }
        (Kind::Maybe | Kind::Flag, Value::Bool(flag)) => return Ok(Json::Bool(*flag)),
        (Kind::Int, _) => "java.lang.Integer",
        (Kind::Float, _) => "java.lang.Float",
        (Kind::Maybe | Kind::Flag, _) => "java.lang.Boolean",
    };
    Err(wrong_class(&class_of(value), to))
}

fn number_of(key: &str, number: i32) -> Result<Json, Fault> {
    let why = match (key, number) {
        ("track_total_hits", ALL) => return Ok(Json::Bool(true)),
        ("track_total_hits", NONE) => return Ok(Json::Bool(false)),
        ("terminate_after", 0) => return Ok(Json::Null),
        (_, 0..) => return Ok(Json::from(number)),
        ("track_total_hits", _) => {
            format!("[track_total_hits] parameter must be positive or equals to -1, got {number}")
        }
        ("terminate_after", _) => "terminateAfter must be > 0".to_owned(),
        _ => format!("[{key}] parameter cannot be negative, found [{number}]"),
    };
    Err(thrown("IllegalArgumentException", why))
}

/// A number that a search may give as a text, without its fraction.
fn whole(given: &Json) -> Option<i32> {
    let number = match given {
        Json::String(text) => text.trim().parse().ok()?,
        given => given.as_f64()?,
    };
    format!("{:.0}", number.trunc()).parse().ok()
}

fn float(given: &Json) -> Option<f32> {
    match given {
        Json::String(text) => text.trim().parse().ok(),
        given => given.to_string().parse().ok(),
    }
}

fn flag(given: &Json) -> bool {
    matches!(given, Json::Bool(true)) || given.as_str() == Some("true")
}
