//! `nested` in an entry of `sort`: which objects of a document give the values it sorts by.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/sort/#sorting-nested-objects>

use num_traits::AsPrimitive;

use crate::{
    error::{ErrorKind, IndexError},
    java_number,
    json_tree::{Field, Kind, Node, Pos},
    search::query::{self, Query},
};

/// The objects of a `nested` field, and those inside them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Among {
    pub path: Option<String>,
    /// What an object matches for its values to count.
    pub filter: Option<Query>,
    /// How many of the objects with a value count, the first ones.
    pub max_children: Option<usize>,
    /// The objects inside these whose values count.
    pub nested: Option<Box<Self>>,
}

/// An error, and where the parser has got to by then.
pub(super) type Refused = Box<(Pos, IndexError)>;

/// How an entry says it: with `nested`, or with the older `nested_path` and `nested_filter`.
#[derive(Debug, Default)]
pub(super) struct Given {
    new: Option<Among>,
    path: Option<String>,
    filter: Option<Query>,
}

impl Given {
    /// Takes the parameter `param`, whose filter `read` reads; false when it is none of the three.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value it cannot read, and for both ways in one entry.
    pub(super) fn take(
        &mut self,
        param: &Field,
        read: fn(&Node) -> Result<Query, Refused>,
    ) -> Result<bool, Refused> {
        match param.name.as_str() {
            "nested" => {
                let new = among(&param.value)?;
                one_way(param, self.path.is_none() && self.filter.is_none())?;
                self.new = Some(new);
            }
            "nested_path" => {
                one_way(param, self.new.is_none())?;
                self.path = Some(param.value.as_text());
            }
            "nested_filter" => {
                let filter = read(&param.value)?;
                one_way(param, self.new.is_none())?;
                self.filter = Some(filter);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// What it says, if anything.
    pub(super) fn among(self) -> Option<Among> {
        self.new.or_else(|| {
            Some(Among {
                path: Some(self.path?),
                filter: self.filter,
                ..Among::default()
            })
        })
    }
}

fn one_way(param: &Field, is_one: bool) -> Result<(), Refused> {
    if is_one {
        return Ok(());
    }
    let reason = "Setting both nested_path/nested_filter and nested not allowed";
    let pos = match param.value.kind {
        Kind::Object(_) => param.value.end,
        _ => param.value.pos,
    };
    Err(Box::new((pos, IndexError::illegal_argument(reason))))
}

fn among(node: &Node) -> Result<Among, Refused> {
    let Some(params) = node.fields() else {
        let reason = "malformed nested sort format, must start with an object";
        return Err(Box::new((node.pos, IndexError::illegal_argument(reason))));
    };
    let mut among = Among::default();
    for Field { name, value, .. } in params {
        match name.as_str() {
            "path" => among.path = Some(text(value)?),
            "filter" => among.filter = Some(filter(value)?),
            "max_children" => among.max_children = Some(count(value)?),
            "nested" => among.nested = Some(Box::new(self::among(value)?)),
            _ => {
                let reason = format!("malformed nested sort format, unknown field name [{name}]");
                return Err(Box::new((value.pos, IndexError::illegal_argument(reason))));
            }
        }
    }
    Ok(among)
}

fn text(value: &Node) -> Result<String, Refused> {
    let Pos { line, col } = value.pos;
    match value.kind {
        Kind::String(_) | Kind::Number(_) | Kind::Bool(_) => Ok(value.as_text()),
        _ => {
            let reason = format!("Can't get text on a {} at {line}:{col}", value.token());
            let error = IndexError::of(ErrorKind::IllegalStateException, reason);
            Err(Box::new((value.pos, error)))
        }
    }
}

/// A whole number, its fraction cut. A negative one takes no object.
fn count(value: &Node) -> Result<usize, Refused> {
    let text = value.as_text();
    let error = match value.kind {
        Kind::String(_) | Kind::Number(_) => match java_number::parse_double(&text) {
            Some(number) => return Ok(number.as_()),
            None => IndexError::number_format(&text),
        },
        _ => {
            let token = match value.kind {
                Kind::Bool(true) => "VALUE_TRUE",
                Kind::Bool(false) => "VALUE_FALSE",
                _ => value.token(),
            };
            let reason =
                format!("Current token ({token}) not numeric, cannot use numeric value accessors");
            IndexError::of(ErrorKind::InputCoercionException, reason)
        }
    };
    Err(Box::new((value.pos, error)))
}

/// The query of a filter.
///
/// # Errors
///
/// Those of the query, under one that says a filter was expected.
pub(super) fn filter(value: &Node) -> Result<Query, Refused> {
    query::parse(value).map_err(|err| {
        let mut pos = value.pos;
        pos.col += 1;
        let error = |pos| IndexError::parsing("Expected nested_filter element.", pos);
        if err.kind == ErrorKind::IllegalArgumentException {
            return Box::new((pos, error(pos).with_caused_by(err)));
        }
        let pos = err.position().unwrap_or(pos);
        Box::new((pos, error(pos).rooted_in(err)))
    })
}

#[cfg(test)]
mod tests;
