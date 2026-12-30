//! Java's `toString`, and the names of the classes of values.

use std::fmt::Write;

use super::{Function, ListKind, MapKind, Object, StreamKind, Value, View, items, walk};
use crate::{
    map::Map,
    types::{Num, Type},
};

/// `String.valueOf(of)`.
#[must_use]
pub fn show(of: &Value) -> String {
    let mut text = String::new();
    write(&mut text, of);
    text
}

fn write(to: &mut String, of: &Value) {
    let before = to.len();
    // Writing to a text does not fail.
    let _ = match of {
        Value::Null => write!(to, "null"),
        Value::Bool(of) => write!(to, "{of}"),
        Value::Byte(of) => write!(to, "{of}"),
        Value::Short(of) => write!(to, "{of}"),
        Value::Char(of) => write!(to, "{}", letter(*of)),
        Value::Int(of) => write!(to, "{of}"),
        Value::Long(of) => write!(to, "{of}"),
        Value::Float(of) => write!(to, "{}", show_float(*of)),
        Value::Double(of) => write!(to, "{}", show_double(*of)),
        Value::Text(of) => {
            write_text(to, of);
            return;
        }
        Value::Object(object) => {
            walk::deeper(|| write_object(to, of, object));
            return;
        }
    };
    walk::written(to.len() - before);
}

/// Writes `of` if a step may still write as much.
fn write_text(to: &mut String, of: &str) {
    if walk::written(of.len()) {
        to.push_str(of);
    }
}

/// The letter of one UTF-16 unit; half a letter cannot be shown.
#[must_use]
pub fn letter(unit: u16) -> char {
    char::from_u32(u32::from(unit)).unwrap_or(char::REPLACEMENT_CHARACTER)
}

fn write_object(to: &mut String, of: &Value, object: &Object) {
    match object {
        Object::List(_, items) => write_items(to, items.borrow().iter(), '[', ']'),
        Object::Set(_, map) => write_items(to, map.borrow().keys(), '[', ']'),
        Object::Map(_, map) => write_map(to, &map.borrow()),
        Object::Entry(key, value, _) => {
            write(to, key);
            to.push('=');
            write(to, &value.borrow());
        }
        Object::View(..) => write_items(to, items(of).unwrap_or_default().iter(), '[', ']'),
        Object::Array(..) => {
            let _ = write!(to, "{}@{:x}", array_name(object), super::hash(of));
        }
        Object::Pattern(pattern) => write_text(to, &pattern.source),
        Object::Builder(text) => write_text(to, &text.borrow()),
        Object::Letters(text) => write_text(to, text),
        Object::Optional(class, value) => {
            to.push_str(class);
            match value {
                Some(value) => write_items(to, std::iter::once(value), '[', ']'),
                None => to.push_str(".empty"),
            }
        }
        Object::Exception(class, why, _) => {
            to.push_str(crate::classes::full_name(class));
            if let Some(why) = why {
                to.push_str(": ");
                write_text(to, why);
            }
        }
        _ => {
            let before = to.len();
            write_one(to, of, object);
            walk::written(to.len() - before);
        }
    }
}

/// Writes an object that holds no others.
fn write_one(to: &mut String, of: &Value, object: &Object) {
    match object {
        Object::Point(lat, lon) => {
            let _ = write!(to, "{}, {}", show_double(*lat), show_double(*lon));
        }
        Object::Bytes(bytes) => {
            to.push('[');
            for (at, byte) in bytes.iter().enumerate() {
                let _ = write!(to, "{}{byte:x}", if at > 0 { " " } else { "" });
            }
            to.push(']');
        }
        Object::Time(time) => to.push_str(&crate::time::text(time)),
        Object::Big(number) => {
            let _ = write!(to, "{number}");
        }
        Object::Count(count) => {
            let _ = write!(to, "{count}");
        }
        _ => {
            let name = class_of(of);
            let _ = write!(to, "{name}@{:x}", super::hash(of));
        }
    }
}

fn write_items<'a>(
    to: &mut String,
    items: impl Iterator<Item = &'a Value>,
    open: char,
    close: char,
) {
    to.push(open);
    for (at, item) in items.enumerate() {
        if at > 0 {
            to.push_str(", ");
        }
        write(to, item);
    }
    to.push(close);
}

fn write_map(to: &mut String, map: &Map) {
    to.push('{');
    for (at, entry) in map.entries().enumerate() {
        if at > 0 {
            to.push_str(", ");
        }
        write(to, &entry.key);
        to.push('=');
        write(to, &entry.value);
    }
    to.push('}');
}

/// `Double.toString(of)`.
#[must_use]
pub fn show_double(of: f64) -> String {
    let is_plain = of == 0.0 || (1e-3..1e7).contains(&of.abs());
    let two = format!("{of:.1e}");
    let is_same = two
        .parse()
        .is_ok_and(|two: f64| two.to_bits() == of.to_bits());
    java(format!("{of:?}"), format!("{of:e}"), two, is_same, is_plain)
}

/// `Float.toString(of)`.
#[must_use]
pub fn show_float(of: f32) -> String {
    let is_plain = of == 0.0 || (1e-3..1e7).contains(&of.abs());
    let two = format!("{of:.1e}");
    let is_same = two
        .parse()
        .is_ok_and(|two: f32| two.to_bits() == of.to_bits());
    java(format!("{of:?}"), format!("{of:e}"), two, is_same, is_plain)
}

/// A number with a power of ten. Java writes two digits at least: `two`, if that is still the same number.
fn java(plain: String, power: String, two: String, is_same: bool, is_plain: bool) -> String {
    if plain.ends_with("inf") {
        return plain.replace("inf", "Infinity");
    }
    if is_plain {
        return plain;
    }
    let is_short = power
        .split_once('e')
        .is_some_and(|(digits, _)| !digits.contains('.'));
    let power = if is_short && is_same { two } else { power };
    match power.split_once('e') {
        Some((digits, tens)) if digits.contains('.') => format!("{digits}E{tens}"),
        Some((digits, tens)) => format!("{digits}.0E{tens}"),
        None => power,
    }
}

/// Java's own name of the class of an array, such as `[I` for `int[]`.
fn array_name(of: &Object) -> String {
    let Object::Array(of, _) = of else {
        return String::new();
    };
    let mut name = "[".to_owned();
    let mut item = of;
    while let Type::Array(inner) = item {
        name.push('[');
        item = inner;
    }
    let letter = match item {
        Type::Bool => "Z",
        Type::Num(Num::Byte) => "B",
        Type::Num(Num::Short) => "S",
        Type::Num(Num::Char) => "C",
        Type::Num(Num::Int) => "I",
        Type::Num(Num::Long) => "J",
        Type::Num(Num::Float) => "F",
        Type::Num(Num::Double) => "D",
        Type::Def | Type::Void => "Ljava.lang.Object;",
        Type::Class(class) => return format!("{name}L{};", class.get().name),
        Type::Array(_) => "",
    };
    name + letter
}

/// The name of the class of a value in Java, as messages have it.
#[must_use]
pub fn class_of(of: &Value) -> String {
    let name = match of {
        Value::Null => "null",
        Value::Bool(_) => "java.lang.Boolean",
        Value::Byte(_) => "java.lang.Byte",
        Value::Short(_) => "java.lang.Short",
        Value::Char(_) => "java.lang.Character",
        Value::Int(_) => "java.lang.Integer",
        Value::Long(_) => "java.lang.Long",
        Value::Float(_) => "java.lang.Float",
        Value::Double(_) => "java.lang.Double",
        Value::Text(_) => "java.lang.String",
        Value::Object(of) => return class_of_object(of),
    };
    name.to_owned()
}

fn class_of_object(of: &Object) -> String {
    let name = match of {
        Object::List(kind, _) => match kind {
            ListKind::Array => "java.util.ArrayList",
            ListKind::Linked => "java.util.LinkedList",
            ListKind::Deque => "java.util.ArrayDeque",
            ListKind::Stack => "java.util.Stack",
            ListKind::Fixed => "java.util.Collections.UnmodifiableRandomAccessList",
            ListKind::Shown => "org.opensearch.ingest.ConditionalProcessor.UnmodifiableIngestList",
            ListKind::Field(kind) => kind.class(),
            ListKind::Sized => "java.util.Arrays.ArrayList",
        },
        Object::Map(kind, _) => match kind {
            MapKind::Hash => "java.util.HashMap",
            MapKind::Linked => "java.util.LinkedHashMap",
            MapKind::Tree => "java.util.TreeMap",
            MapKind::Fixed => "java.util.Collections.UnmodifiableMap",
            MapKind::Shown => "org.opensearch.ingest.ConditionalProcessor.UnmodifiableIngestData",
        },
        Object::Set(kind, _) => match kind {
            MapKind::Hash => "java.util.HashSet",
            MapKind::Linked => "java.util.LinkedHashSet",
            MapKind::Tree => "java.util.TreeSet",
            MapKind::Fixed | MapKind::Shown => "java.util.Collections.UnmodifiableSet",
        },
        Object::Array(of, _) => return format!("{}[]", of.name()),
        Object::Entry(..) => "java.util.Map.Entry",
        Object::Iterator(_) => "java.util.Iterator",
        Object::Builder(_) => "java.lang.StringBuilder",
        Object::Optional(class, _) => return format!("java.util.{class}"),
        Object::Exception(class, ..) => crate::classes::full_name(class),
        Object::Stream(kind, _) => match kind {
            StreamKind::Any => "java.util.stream.Stream",
            StreamKind::Int => "java.util.stream.IntStream",
            StreamKind::Long => "java.util.stream.LongStream",
            StreamKind::Double => "java.util.stream.DoubleStream",
        },
        Object::Collector(_) => "java.util.stream.Collector",
        Object::Pattern(_) => "java.util.regex.Pattern",
        Object::Matcher(_) => "java.util.regex.Matcher",
        Object::View(view, _) => match view {
            View::Keys => "java.util.HashMap.KeySet",
            View::Values => "java.util.HashMap.Values",
            View::Entries => "java.util.HashMap.EntrySet",
        },
        Object::Lookup(lookup) => lookup.class(),
        Object::Stored(_) => "org.opensearch.search.lookup.FieldLookup",
        Object::Point(..) => "org.opensearch.common.geo.GeoPoint",
        Object::Bytes(_) => "org.apache.lucene.util.BytesRef",
        Object::Big(_) => "java.math.BigInteger",
        Object::Count(_) => {
            "org.opensearch.search.aggregations.bucket.terms.heuristic.ScriptHeuristic.LongAccessor"
        }
        Object::Facts(class, _) => class,
        Object::Letters(_) => "org.apache.lucene.analysis.tokenattributes.PackedTokenAttributeImpl",
        Object::Time(time) => time.class(),
        Object::Plain(class, _) => class.get().name,
        Object::Function(Function::Order(_)) => "java.util.Comparator",
        Object::Function(_) => "java.lang.Object",
    };
    name.to_owned()
}
