//! Exceptions, which a script may throw and catch.

use super::{Done, Listed, Native, given::object};
use crate::{
    fault::null,
    run::Run,
    value::{Object, Value, show},
};

fn message(_: &mut Run<'_>, of: &[Value]) -> Done {
    match object(of, 0)? {
        Object::Exception(_, why, _) => Ok(why.as_deref().map_or(Value::Null, Value::text)),
        _ => Err(null()),
    }
}

/// `new Class()` and `new Class("why")` of the exception `class`.
fn made(run: &Run<'_>, class: &'static str, of: &[Value]) -> Value {
    let why = of.first().filter(|why| !why.is_null()).map(show);
    Value::object(Object::Exception(class, why, run.place))
}

const HAS: &[(&str, Native)] = &[
    ("String getMessage()", message),
    ("String getLocalizedMessage()", message),
];

macro_rules! exception {
    ($package:literal, $name:literal $(, $is:literal)?) => {
        Listed {
            name: concat!($package, ".", $name),
            is: &["Object" $(, $is)?],
            makes: &[
                ("()", |run, of| Ok(made(run, $name, of))),
                ("(String)", |run, of| Ok(made(run, $name, of))),
            ],
            has: HAS,
            ..Listed::PLAIN
        }
    };
}

pub(super) static CLASSES: &[Listed] = &[
    exception!("java.lang", "Exception"),
    exception!("java.lang", "RuntimeException", "Exception"),
    exception!("java.lang", "ArithmeticException", "RuntimeException"),
    exception!("java.lang", "ArrayStoreException", "RuntimeException"),
    exception!("java.lang", "ClassCastException", "RuntimeException"),
    exception!("java.lang", "ClassNotFoundException", "Exception"),
    exception!("java.lang", "CloneNotSupportedException", "Exception"),
    exception!("java.lang", "IllegalArgumentException", "RuntimeException"),
    exception!("java.lang", "IllegalStateException", "RuntimeException"),
    exception!("java.lang", "IndexOutOfBoundsException", "RuntimeException"),
    exception!(
        "java.lang",
        "ArrayIndexOutOfBoundsException",
        "IndexOutOfBoundsException"
    ),
    exception!(
        "java.lang",
        "StringIndexOutOfBoundsException",
        "IndexOutOfBoundsException"
    ),
    exception!("java.lang", "InterruptedException", "Exception"),
    exception!(
        "java.lang",
        "NegativeArraySizeException",
        "RuntimeException"
    ),
    exception!("java.lang", "NoSuchFieldException", "Exception"),
    exception!("java.lang", "NoSuchMethodException", "Exception"),
    exception!("java.lang", "NullPointerException", "RuntimeException"),
    exception!(
        "java.lang",
        "NumberFormatException",
        "IllegalArgumentException"
    ),
    exception!("java.lang", "SecurityException", "RuntimeException"),
    exception!(
        "java.lang",
        "UnsupportedOperationException",
        "RuntimeException"
    ),
    exception!(
        "java.util",
        "ConcurrentModificationException",
        "RuntimeException"
    ),
    exception!("java.util", "EmptyStackException", "RuntimeException"),
    exception!(
        "java.util",
        "IllegalFormatException",
        "IllegalArgumentException"
    ),
    exception!(
        "java.util",
        "IllegalFormatConversionException",
        "IllegalFormatException"
    ),
    exception!(
        "java.util",
        "MissingFormatArgumentException",
        "IllegalFormatException"
    ),
    exception!(
        "java.util",
        "UnknownFormatConversionException",
        "IllegalFormatException"
    ),
    exception!("java.util", "NoSuchElementException", "RuntimeException"),
    exception!(
        "java.util",
        "InputMismatchException",
        "NoSuchElementException"
    ),
    exception!("java.time", "DateTimeException", "RuntimeException"),
    exception!(
        "java.time.format",
        "DateTimeParseException",
        "DateTimeException"
    ),
    exception!(
        "java.time.temporal",
        "UnsupportedTemporalTypeException",
        "DateTimeException"
    ),
    exception!("java.time.zone", "ZoneRulesException", "DateTimeException"),
];
