//! What scripts read of a document: the values of its fields, points and bytes.

use super::{
    Done, Listed, Native,
    given::{count, double, int, is, items, object, value},
};
use crate::{
    fault::{Fault, null},
    run::dynamic::outside,
    types::{Num, Type},
    value::{FieldKind, ListKind, Object, Value, equal},
};

/// The first value of a field.
fn first(of: &[Value]) -> Done {
    at(of, 0)
}

fn at(of: &[Value], place: i32) -> Done {
    let Object::List(kind, items) = object(of, 0)? else {
        return Err(null());
    };
    let items = items.borrow();
    let item = usize::try_from(place).ok().and_then(|at| items.get(at));
    item.cloned()
        .ok_or_else(|| outside(*kind, place, items.len()))
}

fn get(_: &mut crate::run::Run<'_>, of: &[Value]) -> Done {
    at(of, int(of, 1)?)
}

fn get_first(_: &mut crate::run::Run<'_>, of: &[Value]) -> Done {
    first(of)
}

/// A class of values, of which `get` and `getValue` give one.
const fn values(kind: FieldKind, has: &'static [(&'static str, Native)]) -> Listed {
    Listed {
        name: kind.class(),
        is: &["AbstractList"],
        has,
        ..Listed::PLAIN
    }
}

pub(super) const CLASSES: &[Listed] = &[
    values(
        FieldKind::Longs,
        &[("Long get(int)", get), ("long getValue()", get_first)],
    ),
    values(
        FieldKind::Doubles,
        &[("Double get(int)", get), ("double getValue()", get_first)],
    ),
    values(
        FieldKind::Strings,
        &[("String get(int)", get), ("String getValue()", get_first)],
    ),
    values(
        FieldKind::Booleans,
        &[("Boolean get(int)", get), ("boolean getValue()", get_first)],
    ),
    values(
        FieldKind::Dates,
        &[
            ("ZonedDateTime get(int)", get),
            ("ZonedDateTime getValue()", get_first),
        ],
    ),
    values(
        FieldKind::Unsigned,
        &[
            ("BigInteger get(int)", get),
            ("BigInteger getValue()", get_first),
        ],
    ),
    values(
        FieldKind::Bytes,
        &[
            ("BytesRef get(int)", get),
            ("BytesRef getValue()", get_first),
        ],
    ),
    values(
        FieldKind::Addresses,
        &[
            ("String get(int)", |_, of| address(of, int(of, 1)?)),
            ("String getValue()", |_, of| address(of, 0)),
        ],
    ),
    values(FieldKind::Points, POINTS),
    Listed {
        name: "org.opensearch.common.geo.GeoPoint",
        has: &[
            ("double getLat()", |_, of| {
                Ok(Value::Double(point(value(of, 0)?)?.0))
            }),
            ("double getLon()", |_, of| {
                Ok(Value::Double(point(value(of, 0)?)?.1))
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "org.apache.lucene.util.BytesRef",
        has: &[
            ("byte[] getBytes()", |_, of| {
                let bytes = bytes(of, 0)?.iter();
                let bytes = bytes.map(|byte| Value::Byte(byte.cast_signed()));
                Ok(Value::array(Type::Num(Num::Byte), bytes.collect()))
            }),
            ("int getOffset()", |_, _| Ok(Value::Int(0))),
            ("int getLength()", |_, of| Ok(count(bytes(of, 0)?.len()))),
            ("boolean bytesEquals(BytesRef)", |_, of| {
                Ok(is(equal(&of[0], value(of, 1)?)))
            }),
            ("String utf8ToString()", |_, of| {
                Ok(Value::text(String::from_utf8_lossy(bytes(of, 0)?)))
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "org.opensearch.search.lookup.FieldLookup",
        has: &[
            ("def getValue()", |_, of| {
                let items = items(&[stored(of)?], 0)?;
                let found = items.first().cloned();
                found.ok_or_else(|| outside(ListKind::Array, 0, 0))
            }),
            ("List getValues()", |_, of| stored(of)),
            ("boolean isEmpty()", |_, of| {
                Ok(is(items(&[stored(of)?], 0)?.is_empty()))
            }),
        ],
        ..Listed::PLAIN
    },
];

/// What is stored of a field.
fn stored(of: &[Value]) -> Done {
    match object(of, 0)? {
        Object::Stored(values) => Ok(values.clone()),
        _ => Err(null()),
    }
}

/// An address: a field without any has nothing first, where other fields throw.
fn address(of: &[Value], place: i32) -> Done {
    if items(of, 0)?.is_empty() {
        return Ok(Value::Null);
    }
    at(of, place)
}

const POINTS: &[(&str, Native)] = &[
    ("org.opensearch.common.geo.GeoPoint get(int)", get),
    ("org.opensearch.common.geo.GeoPoint getValue()", get_first),
    ("double getLat()", |_, of| {
        Ok(Value::Double(point(&first(of)?)?.0))
    }),
    ("double getLon()", |_, of| {
        Ok(Value::Double(point(&first(of)?)?.1))
    }),
    ("double[] getLats()", |_, of| all(of, |(lat, _)| lat)),
    ("double[] getLons()", |_, of| all(of, |(_, lon)| lon)),
    ("double arcDistance(double,double)", |run, of| {
        run.help("arcDistance", &[first(of)?, of[1].clone(), of[2].clone()])
    }),
    (
        "double arcDistanceWithDefault(double,double,double)",
        |run, of| {
            if items(of, 0)?.is_empty() {
                return Ok(Value::Double(double(of, 3)?));
            }
            run.help("arcDistance", &[first(of)?, of[1].clone(), of[2].clone()])
        },
    ),
    ("double planeDistance(double,double)", |run, of| {
        run.help("planeDistance", &[first(of)?, of[1].clone(), of[2].clone()])
    }),
    (
        "double planeDistanceWithDefault(double,double,double)",
        |run, of| {
            if items(of, 0)?.is_empty() {
                return Ok(Value::Double(double(of, 3)?));
            }
            run.help("planeDistance", &[first(of)?, of[1].clone(), of[2].clone()])
        },
    ),
    ("double geohashDistance(String)", |run, of| {
        run.help("geohashDistance", &[first(of)?, of[1].clone()])
    }),
    (
        "double geohashDistanceWithDefault(String,double)",
        |run, of| {
            if items(of, 0)?.is_empty() {
                return Ok(Value::Double(double(of, 2)?));
            }
            run.help("geohashDistance", &[first(of)?, of[1].clone()])
        },
    ),
];

fn all(of: &[Value], part: fn((f64, f64)) -> f64) -> Done {
    let points = items(of, 0)?;
    let parts = points.iter().map(|of| Ok(Value::Double(part(point(of)?))));
    let parts = parts.collect::<Result<_, Fault>>()?;
    Ok(Value::array(Type::Num(Num::Double), parts))
}

fn point(of: &Value) -> Result<(f64, f64), Fault> {
    match of {
        Value::Object(object) => match &**object {
            Object::Point(lat, lon) => Ok((*lat, *lon)),
            _ => Err(null()),
        },
        _ => Err(null()),
    }
}

fn bytes(of: &[Value], at: usize) -> Result<&[u8], Fault> {
    match object(of, at)? {
        Object::Bytes(bytes) => Ok(bytes),
        _ => Err(null()),
    }
}
