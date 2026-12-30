//! `Object`, what it is compared by, and `Objects`.

use super::{
    Done, Listed,
    given::{int, is, object, value},
    math::whole,
};
use crate::{
    fault::{Fault, null, plain, thrown},
    run::Run,
    value::{Object, Value, compare, equal, hash, show, walk},
};

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.lang.Object",
        is: &[],
        has: &[
            ("boolean equals(Object)", super::strings::EQUALS),
            ("int hashCode()", |_, of| {
                Ok(Value::Int(hash(value(of, 0)?)))
            }),
            ("String toString()", |_, of| {
                Ok(Value::text(show(value(of, 0)?)))
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.Comparable",
        has: &[("int compareTo(def)", |_, of| {
            Ok(Value::Int(match (value(of, 0)?, value(of, 1)?) {
                (Value::Text(one), Value::Text(two)) => super::text::difference(one, two),
                (one, two) => whole(compare(one, two)?),
            }))
        })],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.Objects",
        has: &[
            ("static int compare(def,def,Comparator)", |run, of| {
                if crate::value::same(&of[0], &of[1]) {
                    return Ok(Value::Int(0));
                }
                run.call(&of[2], vec![of[0].clone(), of[1].clone()])
            }),
            ("static boolean deepEquals(Object,Object)", |_, of| {
                Ok(is(deep(&of[0], &of[1])))
            }),
            (
                "static boolean equals(Object,Object)",
                super::strings::EQUALS,
            ),
            ("static int hash(Object[])", |_, of| {
                let items = super::given::items(of, 0)?;
                Ok(Value::Int(hash_of(&items)))
            }),
            ("static int hashCode(Object)", |_, of| {
                Ok(Value::Int(if of[0].is_null() { 0 } else { hash(&of[0]) }))
            }),
            ("static boolean isNull(Object)", |_, of| {
                Ok(is(of[0].is_null()))
            }),
            ("static boolean nonNull(Object)", |_, of| {
                Ok(is(!of[0].is_null()))
            }),
            ("static def requireNonNull(def)", |_, of| {
                required(&of[0], None)
            }),
            ("static def requireNonNull(def,String)", |_, of| {
                required(&of[0], Some(&of[1]))
            }),
            ("static String toString(Object)", |_, of| {
                Ok(Value::text(show(&of[0])))
            }),
            ("static String toString(Object,String)", |_, of| {
                Ok(if of[0].is_null() {
                    of[1].clone()
                } else {
                    Value::text(show(&of[0]))
                })
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.System",
        has: &[
            ("static void arraycopy(Object,int,Object,int,int)", copy),
            ("static long currentTimeMillis()", |_, _| {
                Ok(Value::Long(since().0))
            }),
            ("static long nanoTime()", |_, _| Ok(Value::Long(since().1))),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.UUID",
        ..Listed::PLAIN
    },
];

/// The milliseconds and the nanoseconds of the clock.
pub(super) fn since() -> (i64, i64) {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let since = since.unwrap_or_default();
    let whole = |of: u128| i64::try_from(of).unwrap_or(i64::MAX);
    (whole(since.as_millis()), whole(since.as_nanos()))
}

/// Java's hash of a list of `items`.
pub(super) fn hash_of(items: &[Value]) -> i32 {
    let next = |sum: i32, item: &Value| {
        let item = if item.is_null() { 0 } else { hash(item) };
        sum.wrapping_mul(31).wrapping_add(item)
    };
    items.iter().fold(1, next)
}

/// Whether two values are equal, arrays by what they hold.
pub(super) fn deep(one: &Value, two: &Value) -> bool {
    let arrays = (
        object(std::slice::from_ref(one), 0),
        object(std::slice::from_ref(two), 0),
    );
    if let (Ok(Object::Array(_, one)), Ok(Object::Array(_, two))) = arrays {
        let (one, two) = (one.borrow(), two.borrow());
        return one.len() == two.len()
            && walk::deeper(|| one.iter().zip(&*two).all(|(one, two)| deep(one, two)));
    }
    equal(one, two)
}

fn required(of: &Value, why: Option<&Value>) -> Done {
    if !of.is_null() {
        return Ok(of.clone());
    }
    Err(why.map_or_else(null, |why| thrown("NullPointerException", show(why))))
}

/// `System.arraycopy`.
fn copy(_: &mut Run<'_>, of: &[Value]) -> Done {
    let (Object::Array(from, source), Object::Array(to, target)) = (object(of, 0)?, object(of, 2)?)
    else {
        return Err(plain("ArrayStoreException"));
    };
    if from != to && (from.is_primitive() || to.is_primitive()) {
        return Err(plain("ArrayStoreException"));
    }
    let (at, put, count) = (int(of, 1)?, int(of, 3)?, int(of, 4)?);
    let outside = |what: &str, at: i32, len: usize| -> Fault {
        let end = i64::from(at) + i64::from(count);
        let why = format!("arraycopy: last {what} index {end} out of bounds for length {len}");
        thrown("ArrayIndexOutOfBoundsException", why)
    };
    let part = |at: i32, len: usize| {
        let (at, count) = (usize::try_from(at).ok()?, usize::try_from(count).ok()?);
        (at + count <= len).then_some(at..at + count)
    };
    let items = {
        let source = source.borrow();
        let from = part(at, source.len()).ok_or_else(|| outside("source", at, source.len()))?;
        source[from].to_vec()
    };
    let mut target = target.borrow_mut();
    let to = part(put, target.len()).ok_or_else(|| outside("destination", put, target.len()))?;
    target[to].clone_from_slice(&items);
    Ok(Value::Null)
}
