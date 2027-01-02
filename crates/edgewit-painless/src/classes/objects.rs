//! `Object`, what it is compared by, and `Objects`.

use super::{
    Done, Listed,
    given::{int, is, object, value},
    math::whole,
};
use crate::{
    fault::{Fault, null, thrown},
    run::{Run, is_a},
    types::Type,
    value::{Object, Value, class_of, compare, equal, hash, show, walk},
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
    let refuse = |why: String| thrown("ArrayStoreException", format!("arraycopy: {why}"));
    let array = |argument: usize, what: &str| match object(of, argument) {
        Ok(Object::Array(class, items)) => Ok((class, items)),
        Ok(_) => {
            let class = class_of(&of[argument]);
            Err(refuse(format!("{what} type {class} is not an array")))
        }
        Err(fault) => Err(fault),
    };
    let ((from, source), (to, target)) = (array(0, "source")?, array(2, "destination")?);
    if from != to && (from.is_primitive() || to.is_primitive()) {
        let (from, to) = (kind(from), kind(to));
        return Err(refuse(format!(
            "type mismatch: can not copy {from}[] into {to}[]"
        )));
    }
    let (at, put, count) = (int(of, 1)?, int(of, 3)?, int(of, 4)?);
    let outside = |why: String| {
        let why = format!("arraycopy: {why}");
        thrown("ArrayIndexOutOfBoundsException", why)
    };
    let (have, room) = (source.borrow().len(), target.borrow().len());
    let sides = [
        ("source", at, have, kind(from)),
        ("destination", put, room, kind(to)),
    ];
    for (what, at, len, kind) in &sides {
        if *at < 0 {
            let why = format!("{what} index {at} out of bounds for {kind}[{len}]");
            return Err(outside(why));
        }
    }
    let count =
        usize::try_from(count).map_err(|_| outside(format!("length {count} is negative")))?;
    for (what, at, len, kind) in &sides {
        let end = usize::try_from(*at).unwrap_or(0) + count;
        if end > *len {
            let why = format!("last {what} index {end} out of bounds for {kind}[{len}]");
            return Err(outside(why));
        }
    }
    let (at, put) = (
        usize::try_from(at).unwrap_or(0),
        usize::try_from(put).unwrap_or(0),
    );
    let items = source.borrow()[at..at + count].to_vec();
    // What comes before an item of another class is copied still.
    for (item, place) in items.into_iter().zip(&mut target.borrow_mut()[put..]) {
        if !item.is_null() && !to.is_primitive() && !is_a(&item, to) {
            return Err(wrong_item(to));
        }
        *place = item;
    }
    Ok(Value::Null)
}

/// What Java calls the items of an array when it copies them.
fn kind(of: &Type) -> String {
    if of.is_primitive() {
        of.name()
    } else {
        "object array".to_owned()
    }
}

/// The refusal to put an item of another class into an array of `class`.
pub(super) fn wrong_item(class: &Type) -> Fault {
    let class = class.name();
    let why = format!(
        "arraycopy: element type mismatch: can not cast one of the elements of java.lang.Object[] to the type of the destination array, {class}"
    );
    thrown("ArrayStoreException", why)
}
