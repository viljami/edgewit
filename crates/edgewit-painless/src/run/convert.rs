//! Casts of values, and what class a value is of.

use super::dynamic::nothing_on;
use crate::{
    classes::{self, ClassId},
    fault::{Fault, null, thrown},
    time::{Time, Zone},
    types::{Cast, Num, Type},
    value::{ListKind, MapKind, Object, Value, View, class_of, letter, wrong_class},
};

/// The class of a value among those that scripts may use.
pub(super) fn runtime_class(of: &Value) -> Option<ClassId> {
    let name = match of {
        Value::Null => return None,
        Value::Object(object) => match &**object {
            Object::List(ListKind::Fixed | ListKind::Shown | ListKind::Sized, _) => "List",
            Object::Map(MapKind::Fixed | MapKind::Shown, _) | Object::Lookup(_) => "Map",
            Object::List(ListKind::Field(kind), _) => kind.class(),
            Object::View(View::Values, _) => "Collection",
            Object::Set(MapKind::Fixed | MapKind::Shown, _) | Object::View(..) => "Set",
            Object::Array(..) => "Object",
            Object::Count(_) => "Number",
            Object::Letters(_) => "CharSequence",
            Object::Plain(class, _) => return Some(*class),
            Object::Exception(class, ..) => class,
            Object::Time(Time::Zone(Zone::Named(_))) => "ZoneId",
            Object::Time(time) if time.class().ends_with("IsoFields.Field") => "TemporalField",
            // A class that no script may name is still an object.
            _ => return classes::named(&class_of(of)).or_else(|| classes::named("Object")),
        },
        _ => return classes::named(&class_of(of)),
    };
    classes::named(name)
}

/// Whether `of`, which is something, is of type `class`.
#[must_use]
pub fn is_a(of: &Value, class: &Type) -> bool {
    match (of, class) {
        (Value::Object(object), Type::Array(item)) => match &**object {
            Object::Array(of, _) => {
                Type::Array(item.clone()).takes(&Type::Array(Box::new(of.clone())))
            }
            _ => false,
        },
        (Value::Object(object), Type::Class(wide)) if matches!(&**object, Object::Function(_)) => {
            // A function is whatever functional interface it was made for.
            wide.lambda().is_some() || wide.get().name == "java.lang.Object"
        }
        (_, Type::Class(wide)) => runtime_class(of).is_some_and(|narrow| narrow.is(*wide)),
        (_, Type::Def) | (Value::Bool(_), Type::Bool) => true,
        (_, Type::Num(num)) => of.num() == Some(*num),
        _ => false,
    }
}

/// Java's name of a value's type, unboxed: `int` for an `Integer`.
fn unboxed(of: &Value) -> String {
    match (of, of.num()) {
        (Value::Bool(_), _) => "boolean".to_owned(),
        (_, Some(num)) => num.names().0.to_owned(),
        _ => class_of(of),
    }
}

fn cannot(how: &str, of: &Value, to: &Type) -> Fault {
    let why = format!("cannot {how}cast def [{}] to {}", unboxed(of), to.name());
    thrown("ClassCastException", why)
}

/// `of` after `cast`.
pub(super) fn convert(cast: &Cast, of: Value) -> Result<Value, Fault> {
    match cast {
        Cast::Number(num) | Cast::Boxed(num) => {
            if of.is_null() {
                return Err(null());
            }
            Ok(of.number_as(*num))
        }
        Cast::Truth if of.is_null() => Err(null()),
        Cast::Same | Cast::Truth => Ok(of),
        Cast::CharToText => Ok(text_of(of)),
        Cast::TextToChar => char_of(&of),
        Cast::Check(class) => {
            if of.is_null() || is_a(&of, class) {
                return Ok(of);
            }
            Err(wrong_class(&class_of(&of), &class.name()))
        }
        Cast::Def { to, is_explicit } => from_def(of, to, *is_explicit),
    }
}

fn text_of(of: Value) -> Value {
    match of {
        Value::Char(unit) => Value::text(letter(unit).to_string()),
        of => of,
    }
}

fn char_of(of: &Value) -> Result<Value, Fault> {
    let why = match of {
        Value::Text(text) => {
            let mut units = text.encode_utf16();
            if let (Some(unit), None) = (units.next(), units.next()) {
                return Ok(Value::Char(unit));
            }
            "cannot cast java.lang.String with length not equal to one to char"
        }
        _ => "cannot cast null java.lang.String to char",
    };
    Err(thrown("ClassCastException", why))
}

fn from_def(of: Value, to: &Type, is_explicit: bool) -> Result<Value, Fault> {
    let how = if is_explicit {
        "explicitly "
    } else {
        "implicitly "
    };
    if of.is_null() {
        return match to {
            Type::Bool => Err(nothing_on("value")),
            _ if !to.is_primitive() => Ok(of),
            _ if is_explicit => Err(nothing_on("value")),
            _ => Err(null()),
        };
    }
    let num = match to {
        Type::Bool => {
            let is_truth = matches!(of, Value::Bool(_));
            return if is_truth {
                Ok(of)
            } else {
                Err(cannot("", &of, to))
            };
        }
        Type::Num(num) => Some(*num),
        _ => to.boxed(),
    };
    if let Some(num) = num {
        let is_char = num == Num::Char && is_explicit;
        return match of.num() {
            Some(from) if is_explicit || from.widens_to(num) => Ok(of.number_as(num)),
            None if is_char && matches!(of, Value::Text(_)) => char_of(&of),
            _ => Err(cannot(how, &of, to)),
        };
    }
    if to.is_class("java.lang.String") {
        return match of {
            Value::Text(_) => Ok(of),
            Value::Char(_) if is_explicit => Ok(text_of(of)),
            _ => Err(cannot(how, &of, to)),
        };
    }
    if is_a(&of, to) {
        return Ok(of);
    }
    if to.is_class("java.lang.Boolean") {
        return Err(cannot(how, &of, to));
    }
    Err(wrong_class(&class_of(&of), &to.name()))
}

/// `of`, which came of something whose type was not known, as a value of type `to`. `is_plain` says that Java has
/// it as a number, not as an object.
pub(super) fn adapt(of: Value, to: &Type, is_plain: bool) -> Result<Value, Fault> {
    let fail = |of: &Value, to: &str| {
        let why = format!("Cannot cast {} to {to}", class_of(of));
        Err(thrown("ClassCastException", why))
    };
    match to {
        Type::Void | Type::Def => Ok(of),
        _ if of.is_null() => {
            if to.is_primitive() {
                Err(null())
            } else {
                Ok(of)
            }
        }
        Type::Num(num) => match of.num() {
            Some(from) if from.widens_to(*num) => Ok(of.number_as(*num)),
            Some(from) if is_plain => {
                let why = format!("Cannot cast from: {} to {}", from.names().0, num.names().0);
                Err(thrown("ClassCastException", why))
            }
            _ => fail(&of, num.names().1),
        },
        Type::Bool if matches!(of, Value::Bool(_)) => Ok(of),
        Type::Bool => fail(&of, "java.lang.Boolean"),
        _ if is_a(&of, to) => Ok(of),
        _ => fail(&of, &to.name()),
    }
}
