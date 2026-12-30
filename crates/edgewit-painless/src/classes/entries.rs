//! The entries of maps, and those that a script makes itself.

use super::{Listed, Native, given::object};
use crate::{
    fault::{Fault, null},
    map::{Kept, Map},
    run::access::{changing, refuse_loop},
    value::{MapKind, Object, Order, Value},
};

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.Map.Entry",
        has: ENTRY,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.AbstractMap.SimpleEntry",
        is: &["Map.Entry"],
        makes: &[
            ("(def,def)", |_, of| Ok(entry(&of[0], &of[1]))),
            ("(Map.Entry)", |_, of| {
                let (key, value) = pair(&of[0])?;
                Ok(entry(&key, &value))
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.AbstractMap.SimpleImmutableEntry",
        is: &["Map.Entry"],
        makes: &[
            ("(def,def)", |_, of| Ok(fixed_entry(&of[0], &of[1]))),
            ("(Map.Entry)", |_, of| {
                let (key, value) = pair(&of[0])?;
                Ok(fixed_entry(&key, &value))
            }),
        ],
        ..Listed::PLAIN
    },
];

/// An entry of no map.
pub(super) fn entry(key: &Value, value: &Value) -> Value {
    Value::object(Object::Entry(key.clone(), value.clone().into(), None))
}

/// The key and the value of an entry.
pub(super) fn pair(of: &Value) -> Result<(Value, Value), Fault> {
    match of {
        Value::Object(object) => match &**object {
            Object::Entry(key, value, _) => Ok((key.clone(), value.borrow().clone())),
            _ => Err(null()),
        },
        _ => Err(null()),
    }
}

fn by(order: Order) -> Value {
    super::functions::order(order)
}

const ENTRY: &[(&str, Native)] = &[
    ("static Comparator comparingByKey()", |_, _| {
        Ok(by(Order::Key(None)))
    }),
    ("static Comparator comparingByKey(Comparator)", |_, of| {
        Ok(by(Order::Key(Some(of[0].clone()))))
    }),
    ("static Comparator comparingByValue()", |_, _| {
        Ok(by(Order::Held(None)))
    }),
    ("static Comparator comparingByValue(Comparator)", |_, of| {
        Ok(by(Order::Held(Some(of[0].clone()))))
    }),
    ("def getKey()", |_, of| Ok(pair(&of[0])?.0)),
    ("def getValue()", |_, of| Ok(pair(&of[0])?.1)),
    ("def setValue(def)", |run, of| {
        let Object::Entry(key, held, map) = object(of, 0)? else {
            return Err(null());
        };
        if let Some(map) = map {
            changing(map)?;
            if run.map_find(map, key)?.is_some() {
                run.map_put(map, key.clone(), of[1].clone())?;
            }
        }
        refuse_loop(&of[0], &of[1])?;
        Ok(held.replace(of[1].clone()))
    }),
];

/// An entry that cannot be changed, as if it were one of a map that cannot be.
fn fixed_entry(key: &Value, value: &Value) -> Value {
    let map = Value::map(MapKind::Fixed, Map::new(Kept::Hashed));
    let value = value.clone().into();
    Value::object(Object::Entry(key.clone(), value, Some(map)))
}
