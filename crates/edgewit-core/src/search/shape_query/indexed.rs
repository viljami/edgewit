//! `indexed_shape`, a query whose shape is in a document, and `percolate` with the `id` of one. The server reads the document
//! before it parses the search, on whatever node that is, and puts the shape or the document into the request ([`fill`]).

use serde_json::{Value, json};

use crate::{
    error::{ErrorKind, IndexError},
    geo::shape::{self, Geometry, Reading},
    json_tree::{self, Field, Kind, Node, Pos},
    search::compile::text,
    sql::rows::value_at,
};

pub(super) const PARAM: &str = "indexed_shape";
/// The query that matches a document.
const PERCOLATE: &str = "percolate";
/// Where [`fill`] puts the shape or the document. OpenSearch passes over names it does not know, so nobody else's is ever read.
pub(in crate::search) const FOUND: &str = "_edgewit_shape";

/// Where [`fill`] puts why there is none: the type of the error, and its reason.
pub(in crate::search) const REFUSED: &str = "_edgewit_refused";

/// A document that a request names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub index: String,
    pub id: String,
    pub routing: Option<String>,
    wanted: Wanted,
    /// Where the object that names it is in the request.
    at: Pos,
}

/// What a request wants of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Wanted {
    /// The shape at this path.
    Shape(String),
    /// All of it, in this version if one is given.
    Whole(Option<String>),
}

/// The text of the parameter `name` of the object `node`.
fn param(node: &Node, name: &str) -> Option<String> {
    let param = node.fields()?.iter().rfind(|param| param.name == name);
    param.map(|param| text(&param.value.to_value()))
}

impl Place {
    /// The document that the `percolate` query `node` names, if it does.
    fn of_document(node: &Node) -> Option<Self> {
        Some(Self {
            id: param(node, "id")?,
            index: param(node, "index")?,
            wanted: Wanted::Whole(param(node, "version")),
            routing: param(node, "routing"),
            at: node.pos,
        })
    }

    fn of_shape(node: &Node) -> Option<Self> {
        let given = |name: &str| param(node, name);
        Some(Self {
            id: given("id")?,
            index: given("index").unwrap_or_else(|| "shapes".to_owned()),
            wanted: Wanted::Shape(given("path").unwrap_or_else(|| "shape".to_owned())),
            routing: given("routing"),
            at: node.pos,
        })
    }

    /// What the request wants of the document that `answer`, that of a `GET`, shows.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a missing document, one in another version, or one without the shape.
    pub fn found_in(&self, answer: &Value) -> Result<Value, IndexError> {
        let source = answer.get("_source");
        match &self.wanted {
            Wanted::Shape(path) => self.shape_in(source, path),
            Wanted::Whole(version) => {
                let named = format!("indexed document [{}/{}]", self.index, self.id);
                let source = source.ok_or_else(|| {
                    if answer["found"] == true {
                        IndexError::illegal_argument(format!("{named} source disabled"))
                    } else {
                        let why = format!("{named} couldn't be found");
                        IndexError::of_kind(ErrorKind::ResourceNotFoundException, why)
                    }
                })?;
                let current = answer["_version"].to_string();
                match version {
                    Some(version) if *version != current => Err(IndexError::of_kind(
                        ErrorKind::VersionConflictEngineException,
                        format!(
                            "[{}]: version conflict, current version [{current}] is different than the one provided [{version}]",
                            self.id
                        ),
                    )),
                    _ => Ok(source.clone()),
                }
            }
        }
    }

    fn shape_in(&self, source: Option<&Value>, path: &str) -> Result<Value, IndexError> {
        let id = &self.id;
        let source = source.ok_or_else(|| {
            IndexError::illegal_argument(format!("Shape with ID [{id}] not found"))
        })?;
        match value_at(source, path) {
            None | Some(Value::Null) => Err(IndexError::of_kind(
                ErrorKind::IllegalStateException,
                format!("Shape with name [{id}] found but missing {path} field"),
            )),
            Some(shape) => Ok(shape.clone()),
        }
    }
}

/// Whether `body`, a request, may name a document.
#[must_use]
pub fn may_be_in(body: &[u8]) -> bool {
    let has = |name: &str| {
        body.windows(name.len())
            .any(|window| window == name.as_bytes())
    };
    has(PARAM) || has(PERCOLATE)
}

/// The documents that `request` names, in the order of the request; none in one that is no JSON.
#[must_use]
pub fn places(request: &str) -> Vec<Place> {
    let mut out = Vec::new();
    if let Ok(node) = json_tree::parse(request) {
        collect(&node, &mut out);
    }
    out
}

fn collect(node: &Node, out: &mut Vec<Place>) {
    match &node.kind {
        Kind::Array(items) => items.iter().for_each(|item| collect(item, out)),
        Kind::Object(params) => {
            for param in params {
                if param.name == PARAM {
                    // A shape beside it goes before it.
                    if is_given(params) {
                        continue;
                    }
                    out.extend(Place::of_shape(&param.value));
                } else if param.name == PERCOLATE
                    && let Some(place) = Place::of_document(&param.value)
                {
                    out.push(place);
                } else {
                    collect(&param.value, out);
                }
            }
        }
        _ => {}
    }
}

/// Whether `params` have the shape itself.
pub(super) fn is_given(params: &[Field]) -> bool {
    params
        .iter()
        .any(|param| param.name == "shape" && param.value.kind != Kind::Null)
}

/// `request` with what was found at each of its [`places`]: the shape or the document, or why there is none.
#[must_use]
pub fn fill(request: &str, found: &[(Place, Result<Value, IndexError>)]) -> String {
    let mut out = String::with_capacity(request.len());
    let mut found = found.iter().peekable();
    let (mut line, mut col) = (1, 1);
    for letter in request.chars() {
        out.push(letter);
        if let Some((_, found)) = found.next_if(|(place, _)| place.at == Pos { line, col }) {
            let (name, value) = match found {
                Ok(shape) => (FOUND, shape.clone()),
                Err(error) => (REFUSED, json!([error.kind.as_str(), error.reason])),
            };
            // Behind the brace that opens the object, which has an `id` at least.
            out.push_str(&[&Value::from(name).to_string(), ":", &value.to_string(), ","].concat());
        }
        (line, col) = if letter == '\n' {
            (line + 1, 1)
        } else {
            (line, col + 1)
        };
    }
    out
}

/// The error that [`fill`] wrote.
pub(in crate::search) fn refusal(value: &Value) -> IndexError {
    let part = |at: usize| value.get(at).and_then(Value::as_str).unwrap_or_default();
    let kinds = [
        ErrorKind::ResourceNotFoundException,
        ErrorKind::VersionConflictEngineException,
        ErrorKind::IllegalStateException,
        ErrorKind::IndexNotFoundException,
        ErrorKind::SecurityException,
    ];
    let kind = kinds.into_iter().find(|kind| kind.as_str() == part(0));
    let kind = kind.unwrap_or(ErrorKind::IllegalArgumentException);
    IndexError::of_kind(kind, part(1))
}

/// The shape that the server put into an `indexed_shape`; `None` for one without an `id`.
pub(super) fn given(node: &Node) -> Result<Option<Geometry>, IndexError> {
    let Some(params) = node.fields() else {
        return Err(IndexError::parsing(
            format!("query does not support [{PARAM}]"),
            node.pos,
        ));
    };
    for param in params {
        if ![FOUND, REFUSED].contains(&&*param.name)
            && matches!(param.value.kind, Kind::Array(_) | Kind::Object(_))
        {
            return Err(IndexError::parsing(
                format!(
                    "unknown token [{}] after [{}]",
                    param.value.token(),
                    param.name
                ),
                param.value.pos,
            ));
        }
    }
    let named = |name: &str| params.iter().find(|param| param.name == name);
    if let Some(refused) = named(REFUSED) {
        return Err(refusal(&refused.value.to_value()));
    }
    match (named("id"), named(FOUND)) {
        (None, _) => Ok(None),
        (Some(_), Some(found)) => {
            // As a field reads it.
            let how = Reading {
                right: true,
                coerce: true,
                ignore_z: true,
            };
            shape::read(&found.value.to_value(), how).map(Some)
        }
        (Some(_), None) => Err(IndexError::illegal_argument(format!(
            "[geo_shape] with an [{PARAM}] is not supported here by Edgewit"
        ))),
    }
}
