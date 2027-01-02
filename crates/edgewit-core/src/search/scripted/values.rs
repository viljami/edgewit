//! The values of a document's fields, as scripts read them from the index.

use std::{cell::RefCell, io};

use edgewit_painless::{
    fault::Fault,
    time::Time,
    value::{FieldKind, ListKind, Object, Value},
};
use num_bigint::BigInt;
use num_traits::AsPrimitive;
use tantivy::DocId;

use super::{
    live::{Segment, no_field},
    read::Read,
};
use crate::{
    error::IndexError,
    fields::{self, ID, INDEX, Indexed, SEQ_NO},
    ip,
    mapping::{FieldType, binary},
    moment::{Moment, PER_MILLI, Unit},
    restrict::{self, Masked},
    search::{
        column::{Columns, Num, points::Points},
        derived,
        sort::single,
    },
};

/// A field in a segment.
#[derive(Debug)]
pub(super) struct Field {
    kind: FieldKind,
    from: From,
    /// The values of the document that was read last.
    last: RefCell<Option<(DocId, Value)>>,
}

/// Where the values of a field are.
enum From {
    /// Nowhere: a `derived` field, whose own script is not run for others.
    Nowhere,
    Id,
    Index,
    SeqNo,
    Columns(Columns),
    /// Numbers that a document has no more digits of than a `float` does.
    Singles(Columns),
    Dates(Columns, Unit),
    Points(Columns, RefCell<Points>),
    /// The `binary` field at this path, in the document itself.
    Bytes(String),
}

impl std::fmt::Debug for From {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("From")
    }
}

/// What a script takes a `derived` field of this type for.
fn without_values(kind: &FieldType) -> FieldKind {
    match kind {
        FieldType::Long => FieldKind::Longs,
        FieldType::Double | FieldType::Float => FieldKind::Doubles,
        FieldType::Boolean => FieldKind::Booleans,
        FieldType::Date(_) => FieldKind::Dates,
        FieldType::GeoPoint => FieldKind::Points,
        FieldType::Ip => FieldKind::Addresses,
        _ => FieldKind::Strings,
    }
}

impl Field {
    /// The field `name` of the index of `segment`.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a field that the index does not have or that has no values to read.
    pub(super) fn open(segment: &Segment, name: &str) -> Result<Self, IndexError> {
        let found = |kind, from| Self {
            kind,
            from,
            last: RefCell::default(),
        };
        match name {
            ID => return Ok(found(FieldKind::Strings, From::Id)),
            INDEX => return Ok(found(FieldKind::Strings, From::Index)),
            SEQ_NO => return Ok(found(FieldKind::Longs, From::SeqNo)),
            "_doc_count" => return Err(fields::no_fielddata(name, name)),
            _ => {}
        }
        let mappings = &segment.of.0.mappings;
        let field = match fields::with_doc_values(mappings, name)? {
            None | Some(FieldType::Object(_)) => {
                let kind = derived::in_scripts(mappings, name)?.ok_or_else(|| no_field(name))?;
                return Ok(found(without_values(&kind), From::Nowhere));
            }
            Some(field) => field,
        };
        let path = &*mappings.target(name);
        // The mask of a word could tell it where the mask of the whole text does not.
        let has_words = matches!(fields::lookup(mappings, path), Some(FieldType::Text(_)));
        let is_whole = matches!(field, FieldType::Keyword) && !has_words;
        if !is_whole && segment.masks(path).is_some() {
            return Err(IndexError::security(format!(
                "a script on masked field [{name}] is not supported by Edgewit yet for a user whose roles mask fields (masked_fields) on [{}]",
                segment.of.0.meta.name
            )));
        }
        let columns = || segment.columns(path);
        let unread = || fields::no_fielddata(path, mappings.type_name(path, field));
        let (kind, from) = match field {
            FieldType::Long | FieldType::Integer | FieldType::Short | FieldType::Byte => {
                (FieldKind::Longs, From::Columns(columns()?))
            }
            FieldType::Double | FieldType::ScaledFloat(_) => {
                (FieldKind::Doubles, From::Columns(columns()?))
            }
            FieldType::Float | FieldType::HalfFloat => {
                (FieldKind::Doubles, From::Singles(columns()?))
            }
            FieldType::UnsignedLong => (FieldKind::Unsigned, From::Columns(columns()?)),
            FieldType::Boolean => (FieldKind::Booleans, From::Columns(columns()?)),
            FieldType::Date(_) | FieldType::DateNanos(_) => {
                let unit = Unit::of(field).ok_or_else(unread)?;
                (FieldKind::Dates, From::Dates(columns()?, unit))
            }
            FieldType::Ip => (FieldKind::Addresses, From::Columns(columns()?)),
            FieldType::GeoPoint => (
                FieldKind::Points,
                From::Points(columns()?, RefCell::default()),
            ),
            FieldType::Keyword | FieldType::Text(_) => {
                (FieldKind::Strings, From::Columns(columns()?))
            }
            FieldType::Binary(_) => (FieldKind::Bytes, From::Bytes(path.to_owned())),
            _ => return Err(unread()),
        };
        Ok(found(kind, from))
    }

    /// The values that the current document of `segment` has.
    ///
    /// # Errors
    ///
    /// Those of reading the index.
    pub(super) fn values(&self, segment: &Segment) -> Result<Value, IndexError> {
        let doc = segment.doc.get();
        if let Some((at, values)) = &*self.last.borrow()
            && *at == doc
        {
            return Ok(values.clone());
        }
        let values = self.read(segment, doc)?;
        let values = Object::List(ListKind::Field(self.kind), RefCell::new(values));
        let values = Value::object(values);
        *self.last.borrow_mut() = Some((doc, values.clone()));
        Ok(values)
    }

    /// The numbers of the current document of `segment` in order: a boolean is 0 or 1, and a date its milliseconds since 1970.
    fn numbers(&self, segment: &Segment) -> Result<Vec<f64>, IndexError> {
        let doc = segment.doc.get();
        let mut numbers: Vec<f64> = match &self.from {
            From::SeqNo => vec![segment.stored()?.seq_no.as_()],
            From::Columns(columns) if self.kind == FieldKind::Booleans => {
                let flags = columns.bools(doc);
                flags.map(|flag| f64::from(u8::from(flag))).collect()
            }
            From::Columns(columns) => columns.numbers(doc).map(Num::as_f64).collect(),
            From::Singles(columns) => {
                let numbers = columns.numbers(doc);
                numbers.map(|number| single(number.as_f64())).collect()
            }
            From::Dates(columns, unit) => {
                let counts = columns.numbers(doc).map(Num::as_i64);
                counts
                    .map(|count| unit.moment(count).millis.as_())
                    .collect()
            }
            From::Nowhere | From::Id | From::Index | From::Points(..) | From::Bytes(_) => {
                Vec::new()
            }
        };
        numbers.sort_by(f64::total_cmp);
        Ok(numbers)
    }

    /// The first place of the document `doc`.
    fn place(&self, doc: DocId) -> Option<(f64, f64)> {
        let From::Points(columns, points) = &self.from else {
            return None;
        };
        let points = points.borrow_mut().of(columns, doc);
        points.first().map(|point| (point.lat, point.lon))
    }

    /// The error for a document without a value.
    pub(super) fn missing(&self) -> Fault {
        self.kind.outside(0, 0)
    }

    fn read(&self, segment: &Segment, doc: DocId) -> Result<Vec<Value>, IndexError> {
        Ok(match &self.from {
            From::Nowhere => Vec::new(),
            From::Id => vec![Value::text(segment.stored()?.id.as_str())],
            From::Index => vec![Value::text(segment.of.0.meta.name.as_str())],
            From::SeqNo => vec![Value::Long(segment.stored()?.seq_no)],
            From::Columns(columns) => self.of_columns(columns, doc),
            From::Singles(columns) => {
                let numbers = columns.numbers(doc).map(|number| single(number.as_f64()));
                doubles(numbers.collect())
            }
            From::Dates(columns, unit) => {
                let mut counts: Vec<i64> = columns.numbers(doc).map(Num::as_i64).collect();
                counts.sort_unstable();
                let moments = counts.into_iter().map(|count| date(unit.moment(count)));
                moments.collect()
            }
            From::Points(columns, points) => {
                let points = points.borrow_mut().of(columns, doc);
                let points = points.into_iter();
                points
                    .map(|point| Value::object(Object::Point(point.lat, point.lon)))
                    .collect()
            }
            From::Bytes(path) => {
                let stored = segment.stored()?;
                let on = &*segment.of.0;
                let source = restrict::source(&on.meta, &stored.source);
                let source = String::from_utf8_lossy(&source);
                let values = fields::extract(&on.mappings, &stored.id, &source).into_iter();
                let mut values: Vec<Vec<u8>> = values
                    .filter_map(|(of, value)| match value {
                        Indexed::Keyword(text) | Indexed::Column(text) if of == *path => {
                            binary::of_values(&text)
                        }
                        _ => None,
                    })
                    .collect();
                values.sort_unstable();
                values.dedup();
                let values = values.into_iter();
                values
                    .map(|bytes| Value::object(Object::Bytes(bytes.into())))
                    .collect()
            }
        })
    }

    fn of_columns(&self, columns: &Columns, doc: DocId) -> Vec<Value> {
        match self.kind {
            FieldKind::Longs => {
                let mut numbers: Vec<i64> = columns.numbers(doc).map(Num::as_i64).collect();
                numbers.sort_unstable();
                numbers.into_iter().map(Value::Long).collect()
            }
            FieldKind::Unsigned => {
                let mut numbers: Vec<BigInt> = columns.numbers(doc).map(whole).collect();
                numbers.sort_unstable();
                let numbers = numbers.into_iter();
                numbers
                    .map(|number| Value::object(Object::Big(number)))
                    .collect()
            }
            FieldKind::Doubles => doubles(columns.numbers(doc).map(Num::as_f64).collect()),
            FieldKind::Booleans => {
                let mut flags: Vec<bool> = columns.bools(doc).collect();
                flags.sort_unstable();
                flags.into_iter().map(Value::Bool).collect()
            }
            _ => {
                let mut texts = columns.texts(doc);
                texts.sort_unstable();
                texts.dedup();
                let is_address = self.kind == FieldKind::Addresses;
                let texts = texts.into_iter().map(|text| {
                    let address = is_address.then(|| ip::decode(&text)).flatten();
                    Value::text(address.unwrap_or(text))
                });
                texts.collect()
            }
        }
    }
}

impl Segment {
    /// What a formula reads of the field `name` of the current document.
    ///
    /// # Errors
    ///
    /// Those of reading the index.
    pub(super) fn number(&self, name: &str, read: Read) -> Result<f64, IndexError> {
        let field = self.opened(name)?;
        if read.is_of_places() {
            return Ok(read.of_place(field.place(self.doc.get())));
        }
        Ok(read.of(&field.numbers(self)?))
    }

    /// The columns of the field at `path`: without values for the documents that have it only in their `nested` objects.
    fn columns(&self, path: &str) -> Result<Columns, IndexError> {
        let mappings = &self.of.0.mappings;
        let is_there = match &self.objects {
            None => mappings.holds(&self.of.0.scope, path),
            Some((objects, _)) => mappings.nested_scope(path) == Some(objects.as_str()),
        };
        if !is_there {
            return Ok(Columns::default());
        }
        let read = || {
            let columns = Columns::open(&self.reader, path)?;
            match &self.objects {
                None => Ok(columns),
                Some((_, objects)) => {
                    let columns = objects.columns(&self.reader, path, columns)?;
                    Ok(columns.unwrap_or_default())
                }
            }
        };
        let columns = read();
        let columns = columns.map(|columns| columns.masked(self.masks(path), path));
        columns.map_err(|error: tantivy::TantivyError| io::Error::other(error).into())
    }

    /// What masks the field at `path`, if something does.
    fn masks(&self, path: &str) -> Option<&Masked> {
        let masks = self.of.0.masks.as_ref();
        masks.filter(|masks| masks.0.masks(path))
    }
}

fn doubles(mut numbers: Vec<f64>) -> Vec<Value> {
    numbers.sort_by(f64::total_cmp);
    numbers.into_iter().map(Value::Double).collect()
}

fn whole(number: Num) -> BigInt {
    match number {
        Num::Int(number) => number.into(),
        Num::Big(number) => number.into(),
        Num::Float(_) => BigInt::ZERO,
    }
}

fn date(at: Moment) -> Value {
    let nanos = at.millis.rem_euclid(1000) * PER_MILLI + i64::from(at.nanos);
    let at = Time::utc(at.millis.div_euclid(1000), nanos);
    Value::object(Object::Time(at))
}
