//! The contexts that a completion suggestion asks for: categories, and cells of the Earth, each with a boost.

use std::collections::BTreeMap;

use super::parse::Parser;
use crate::{
    analysis::params,
    completion::contexts,
    error::{ErrorKind, IndexError},
    geo::{self, Point, Refusal, hash},
    json_tree::{self, Field, Kind, Node},
    mapping::{ContextField, ContextKind},
};

/// What the texts to complete must belong to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Wanted {
    /// By the start of the terms that have them ([`contexts::start`]).
    contexts: BTreeMap<String, Match>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Match {
    boost: u32,
    /// Whether a longer context matches too.
    is_prefix: bool,
}

/// A context as the search names it.
struct Named {
    values: Vec<(String, bool)>,
    boost: u32,
}

impl Wanted {
    /// Reads `text`, the JSON of a suggestion's `contexts` on a field with `fields`.
    ///
    /// # Errors
    ///
    /// OpenSearch's errors for a context that the field does not have, one that does not parse, and none at all.
    pub fn parse(text: Option<&str>, fields: &[ContextField]) -> Result<Self, IndexError> {
        let node = json_tree::parse(text.unwrap_or("{}")).map_err(IndexError::parse)?;
        let mut wanted = Self::default();
        let mut by_name = BTreeMap::new();
        for named in node.fields().unwrap_or_default() {
            let field = contexts::find(fields, &named.name)?;
            let items = match &named.value.kind {
                Kind::Array(items) => items.as_slice(),
                _ => std::slice::from_ref(&named.value),
            };
            let read = items.iter().map(|item| match field.kind {
                ContextKind::Category => category(item),
                kind @ ContextKind::Geo(_) => place(item, kind.length()),
            });
            by_name.insert(&named.name, read.collect::<Result<Vec<Named>, _>>()?);
        }
        for (of, field) in fields.iter().enumerate() {
            for named in by_name.get(&field.name).into_iter().flatten() {
                for (value, is_prefix) in &named.values {
                    contexts::check_wanted(of, value)?;
                    let found = Match {
                        boost: named.boost,
                        is_prefix: *is_prefix,
                    };
                    wanted.contexts.insert(contexts::start(of, value), found);
                }
            }
        }
        if wanted.contexts.is_empty() {
            return Err(IndexError::illegal_argument(
                "Missing mandatory contexts in context query",
            ));
        }
        Ok(wanted)
    }

    /// What the terms to read start with, and whether that is all of their context. None starts with another.
    pub fn starts(&self) -> impl Iterator<Item = (String, bool)> {
        let is_within = |start: &str| {
            let mut others = self.contexts.iter();
            others.any(|(other, found)| {
                found.is_prefix && start != other && start.starts_with(other.as_str())
            })
        };
        let starts = self
            .contexts
            .iter()
            .filter(move |(start, _)| !is_within(start));
        starts.map(|(start, found)| {
            if found.is_prefix {
                (start.clone(), false)
            } else {
                (format!("{start}{}", contexts::END), true)
            }
        })
    }

    /// The boost of a text with the context `value` of the field's context number `of`; `None` for one that is not asked
    /// for. As in Lucene it is that of the longest context which `value` starts with.
    pub fn boost(&self, (of, value): (usize, &str)) -> Option<u32> {
        let context = contexts::start(of, value);
        let starts = self
            .contexts
            .iter()
            .filter(|(start, _)| context.starts_with(start.as_str()));
        let mut longest = None;
        let mut is_wanted = false;
        // In their order a start comes before what it is the start of.
        for (start, found) in starts {
            is_wanted |= found.is_prefix || *start == context;
            longest = Some(found.boost);
        }
        longest.filter(|_| is_wanted)
    }
}

fn category(node: &Node) -> Result<Named, IndexError> {
    let refused = |what: &str| {
        IndexError::of(
            ErrorKind::XContentParseException,
            format!("category context must be {what}string, number or boolean"),
        )
    };
    let mut named = Named {
        values: Vec::new(),
        boost: 1,
    };
    match &node.kind {
        Kind::Object(params) => {
            let on = Parser("category");
            let (mut value, mut is_prefix) = (None, false);
            for param in params {
                let read = match param.name.as_str() {
                    "context" if is_text(&param.value) => {
                        value = Some(params::text(&param.value.to_value()));
                        Ok(())
                    }
                    "boost" => boost(&on, param).map(|boost| named.boost = boost),
                    "prefix" => on.flag(param).map(|flag| is_prefix = flag),
                    _ => Err(on.unknown(param)),
                };
                read.map_err(|_| refused("a "))?;
            }
            let value =
                value.ok_or_else(|| IndexError::illegal_argument("category must not be null"))?;
            named.values.push((value, is_prefix));
        }
        _ if is_text(node) => named.values.push((params::text(&node.to_value()), false)),
        _ => return Err(refused("an object, ")),
    }
    Ok(named)
}

fn is_text(node: &Node) -> bool {
    matches!(node.kind, Kind::String(_) | Kind::Number(_) | Kind::Bool(_))
}

fn boost(on: &Parser, param: &Field) -> Result<u32, IndexError> {
    let boost = on.whole(param)?;
    u32::try_from(boost)
        .ok()
        .filter(|boost| *boost > 0)
        .ok_or_else(|| {
            let reason = "boost must be greater than 0";
            on.failed(param, IndexError::illegal_argument(reason))
        })
}

/// Reads a place, for a context whose cells have geohashes of `length` letters.
fn place(node: &Node, length: usize) -> Result<Named, IndexError> {
    let mut boosted = 1;
    let (mut precision, mut neighbours) = (hash::LONGEST, Vec::new());
    let point = match &node.kind {
        Kind::String(text) => hash::corner(text).map_err(malformed)?,
        Kind::Object(params) => {
            let on = Parser("geo");
            let (mut point, mut lat, mut lon) = (None, None, None);
            for param in params {
                match (param.name.as_str(), &param.value.kind) {
                    ("context", Kind::Object(_)) => {
                        let value = param.value.to_value();
                        let read = geo::parse_any(&value).map_err(|why| {
                            let what = "failed to parse field [context]";
                            let cause = malformed(why);
                            IndexError::x_content(param.value.end, "geo", what, Some(cause))
                        })?;
                        point = Some(read);
                    }
                    ("boost", _) => boosted = boost(&on, param)?,
                    ("precision", Kind::Number(_) | Kind::String(_)) => {
                        precision = cell(&param.value)
                            .and_then(|length| within(length, "precision"))
                            .map_err(|cause| on.failed(param, cause))?;
                    }
                    ("neighbours", Kind::Number(_) | Kind::String(_)) => {
                        neighbours = around(std::slice::from_ref(&param.value))
                            .map_err(|(_, cause)| on.failed(param, cause))?;
                    }
                    ("neighbours", Kind::Array(items)) => {
                        neighbours = around(items).map_err(|(item, cause)| {
                            let what = "failed to parse field [neighbours]";
                            let pos = item.map_or(param.value.end, |item| item.pos);
                            IndexError::x_content(pos, "geo", what, Some(cause))
                        })?;
                    }
                    ("lat", _) => lat = Some(degrees(&on, param)?),
                    ("lon", _) => lon = Some(degrees(&on, param)?),
                    ("context" | "precision" | "neighbours", _) => {
                        return Err(on.other_kind(param));
                    }
                    _ => return Err(on.unknown(param)),
                }
            }
            let apart = || {
                Some(Point {
                    lat: lat?,
                    lon: lon?,
                })
            };
            point
                .or_else(apart)
                .ok_or_else(|| IndexError::illegal_argument("geoPoint must not be null"))?
        }
        _ => return Err(IndexError::parse("geo context must be an object or string")),
    };
    let own = hash::of(point, length.min(precision));
    let mut cells = vec![own.clone()];
    if neighbours.is_empty() && own.len() == length {
        cells.extend(hash::neighbours(&own));
    }
    for shorter in neighbours
        .into_iter()
        .filter(|shorter| *shorter < own.len())
    {
        let cell = &own[..shorter];
        cells.push(cell.to_owned());
        cells.extend(hash::neighbours(cell));
    }
    let values = cells.into_iter().map(|cell| {
        let is_prefix = cell.len() < length;
        (cell, is_prefix)
    });
    Ok(Named {
        values: values.collect(),
        boost: boosted,
    })
}

/// A geohash length, or the one for a distance.
fn cell(node: &Node) -> Result<i64, IndexError> {
    let text = match &node.kind {
        Kind::Number(number) => {
            let whole = number.as_f64().unwrap_or_default().trunc();
            return Ok(format!("{whole:.0}").parse().unwrap_or(i64::MAX));
        }
        Kind::String(text) => text,
        _ => {
            let reason = format!("expected value but got [{}]", node.token());
            return Err(IndexError::illegal_argument(reason));
        }
    };
    if let Ok(length) = text.parse() {
        return Ok(length);
    }
    let metres = geo::metres(text).ok_or_else(|| IndexError::number_format(text))?;
    let length = hash::length_for(metres);
    if length > hash::LONGEST {
        return Err(IndexError::illegal_argument(format!(
            "Invalid geohash aggregation precision of {length}. Must be between 1 and 12."
        )));
    }
    Ok(i64::try_from(length).unwrap_or(i64::MAX))
}

fn within(length: i64, what: &str) -> Result<usize, IndexError> {
    let length = usize::try_from(length).ok();
    length
        .filter(|length| (1..=hash::LONGEST).contains(length))
        .ok_or_else(|| IndexError::illegal_argument(format!("{what} must be between 1 and 12")))
}

/// The lengths of `neighbours`; an error comes with the item that does not parse, if it is not one out of range.
fn around(items: &[Node]) -> Result<Vec<usize>, (Option<&Node>, IndexError)> {
    let lengths = items
        .iter()
        .map(|item| cell(item).map_err(|cause| (Some(item), cause)));
    let lengths = lengths.collect::<Result<Vec<_>, _>>()?;
    let lengths = lengths
        .into_iter()
        .map(|length| within(length, "neighbour value"));
    lengths
        .collect::<Result<_, _>>()
        .map_err(|cause| (None, cause))
}

fn degrees(on: &Parser, param: &Field) -> Result<f64, IndexError> {
    match &param.value.kind {
        Kind::Number(number) => Ok(number.as_f64().unwrap_or_default()),
        Kind::String(text) => crate::java_number::parse_double(text)
            .ok_or_else(|| on.failed(param, IndexError::number_format(text))),
        _ => Err(on.other_kind(param)),
    }
}

fn malformed(why: Refusal) -> IndexError {
    let (Refusal::Malformed(why) | Refusal::OutOfRange(why)) = why;
    IndexError::parse(why)
}
