//! Objects read as OpenSearch's `ConstructingObjectParser` reads them: an object is built once all its parts are there, and
//! an error says where the parser stood.

use serde_json::Value;

use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node, Pos},
    search::params,
    suggest,
};

/// An error, and where the parser stood when it came.
pub struct Stopped {
    pub at: Pos,
    pub error: Box<IndexError>,
}

pub type Read<T> = Result<T, Stopped>;

/// What a kind of object is made of.
pub struct Shape {
    pub name: &'static str,
    /// The parts that it cannot do without.
    pub required: &'static [&'static str],
    pub optional: &'static [&'static str],
}

impl Shape {
    /// Reads each part of `node` with `read` into a `T`, and builds the object with `make`.
    pub fn read<T: Default, B>(
        &self,
        node: &Node,
        read: impl Fn(&mut T, &Field) -> Read<()>,
        make: impl Fn(&T) -> Result<B, IndexError>,
    ) -> Read<(T, B)> {
        let fields = params::object(self.name, node).map_err(|error| at(node.pos, error))?;
        let mut parts = T::default();
        let (mut seen, mut built) = (Vec::new(), None);
        for field in fields {
            read(&mut parts, field)?;
            let name = field.name.as_str();
            if !self.required.contains(&name) && !self.optional.contains(&name) {
                continue;
            }
            seen.push(name);
            if seen.len() == self.required.len() + self.optional.len() {
                let end = field.value.closes();
                built = Some(make(&parts).map_err(|error| {
                    let error = params::unbuilt(self.name, error);
                    self.failed(field, at(end, error))
                })?);
            }
        }
        let missing: Vec<&str> = self
            .required
            .iter()
            .copied()
            .filter(|name| !seen.contains(name))
            .collect();
        if !missing.is_empty() {
            let why = format!("Required [{}]", missing.join(", "));
            return Err(at(node.end, IndexError::illegal_argument(why)));
        }
        let built = match built {
            Some(built) => built,
            None => {
                make(&parts).map_err(|error| at(node.end, params::unbuilt(self.name, error)))?
            }
        };
        Ok((parts, built))
    }

    /// The error for `field`, whose value could not be read because of `why`.
    pub fn failed(&self, field: &Field, why: Stopped) -> Stopped {
        let what = format!("failed to parse field [{}]", field.name);
        let error = IndexError::x_content(why.at, self.name, &what, Some(*why.error));
        at(why.at, error)
    }

    /// The error for a field that these objects do not have.
    pub fn unknown(&self, field: &Field) -> Stopped {
        let known = [self.required, self.optional].concat();
        at(
            field.value.pos,
            suggest::unknown_among(self.name, field, &known),
        )
    }

    /// The error for a value of a kind that `field` does not take.
    pub fn refused(&self, field: &Field) -> Stopped {
        at(field.value.pos, params::refused(self.name, field))
    }

    pub fn text(&self, field: &Field) -> Read<String> {
        params::string(self.name, field).map_err(|error| at(field.value.pos, error))
    }

    pub fn whole(&self, field: &Field) -> Read<i32> {
        params::whole(self.name, field).map_err(|error| at(field.value.pos, error))
    }

    /// A whole number of 64 bits.
    pub fn long(&self, field: &Field) -> Read<i64> {
        let (Kind::Number(_) | Kind::String(_)) = &field.value.kind else {
            return Err(self.refused(field));
        };
        params::number(&field.value).map_err(|why| {
            let why = IndexError::illegal_argument(why.reason);
            self.failed(field, at(field.value.pos, why))
        })
    }

    pub fn flag(&self, field: &Field) -> Read<bool> {
        params::flag(self.name, field).map_err(|error| at(field.value.pos, error))
    }

    /// The texts of a list, or the one that stands in its place.
    pub fn texts(&self, field: &Field) -> Read<Vec<String>> {
        match &field.value.kind {
            Kind::Array(nodes) => nodes
                .iter()
                .map(|node| params::text(node).map_err(|why| self.failed(field, at(node.pos, why))))
                .collect(),
            _ => Ok(vec![self.text(field)?]),
        }
    }

    /// The value of `field`, an object.
    pub fn object(&self, field: &Field) -> Read<Value> {
        match &field.value.kind {
            Kind::Object(_) => Ok(field.value.to_value()),
            _ => Err(self.refused(field)),
        }
    }

    /// The objects of a list, or the one that stands in its place.
    pub fn each<T>(&self, field: &Field, read: impl Fn(&Node) -> Read<T>) -> Read<Vec<T>> {
        let nodes = match &field.value.kind {
            Kind::Array(nodes) => nodes.as_slice(),
            Kind::Object(_) => std::slice::from_ref(&field.value),
            _ => return Err(self.refused(field)),
        };
        let read = |node| read(node).map_err(|why| self.failed(field, why));
        nodes.iter().map(read).collect()
    }
}

pub fn at(at: Pos, error: IndexError) -> Stopped {
    let error = Box::new(error);
    Stopped { at, error }
}
