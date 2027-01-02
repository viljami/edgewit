//! `indexed_shape`, a query whose shape is in a document, and `percolate` with the `id` of one. The server reads the document
//! before it parses the search, on whatever node that is, and puts the shape or the document into the request ([`fill`]).
//! So it does for the documents of a `more_like_this`, whose words it puts there, for the values of a `terms` lookup, and for
//! the model of an `sltr`.

use edgewit_ltr::element;
use serde_json::{Value, json};

use crate::{
    error::{ErrorKind, IndexError, ResourceType},
    geo::shape::{self, Geometry, Reading, Surface},
    json_tree::{self, Field, Kind, Node, Pos},
    search::{
        compile::text,
        ltr::stored,
        more_like_this,
        terms_lookup::{Lookup, Of},
    },
    sql::rows::value_at,
    term_vectors::{Request, values},
};

pub(super) const PARAM: &str = "indexed_shape";
/// The query that matches a document.
const PERCOLATE: &str = "percolate";
/// The query that finds documents like others.
const LIKE: &str = "more_like_this";
/// The query whose values may be in documents.
const TERMS: &str = "terms";
/// Where [`fill`] puts the shape or the document. OpenSearch passes over names it does not know, so nobody else's is ever read.
pub const FOUND: &str = "_edgewit_shape";

/// Where [`fill`] puts why there is none: the error as [`told`] gives it.
pub(in crate::search) const REFUSED: &str = "_edgewit_refused";

/// A document that a request names.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// Empty when a `more_like_this` names none: the document is in the indices that are searched.
    pub index: String,
    pub id: String,
    pub routing: Option<String>,
    wanted: Wanted,
    /// Where the object that names it is in the request.
    at: Pos,
}

/// What a request wants of a document.
#[derive(Debug, Clone, PartialEq)]
enum Wanted {
    /// The shape at this path.
    Shape(String),
    /// All of it, in this version if one is given.
    Whole(Option<String>),
    /// Its words.
    Words(Box<Request>),
    /// The values of a `terms` query.
    Values(Box<Lookup>),
    /// All of it, which is a model or a set of features.
    Features(stored::Wanted),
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

    /// The document `node` of a `more_like_this`, when it is one to look for.
    fn of_liked(node: &Node) -> Option<Self> {
        let request = more_like_this::item(node).ok()?.request()?;
        Some(Self {
            index: request.index.clone().unwrap_or_default(),
            id: request.id.clone().unwrap_or_default(),
            routing: request.routing.clone(),
            wanted: Wanted::Words(Box::new(request)),
            at: node.pos,
        })
    }

    /// The model or the features that the `sltr` query `node` names, if it does.
    fn of_features(node: &Node) -> Option<Self> {
        let wanted = stored::wanted(node)?;
        Some(Self {
            index: wanted.index.clone(),
            id: element::id(wanted.kind, &wanted.name),
            routing: None,
            wanted: Wanted::Features(wanted),
            at: node.pos,
        })
    }

    /// The documents that the field `node` of a `terms` query names, if it does.
    fn of_values(node: &Node) -> Option<Self> {
        let lookup = Lookup::of_field(node)?;
        Some(Self {
            index: lookup.index.clone(),
            id: match &lookup.of {
                Of::Id(id) => id.clone(),
                Of::Query(_) => String::new(),
            },
            routing: lookup.routing.clone(),
            wanted: Wanted::Values(Box::new(lookup)),
            at: node.pos,
        })
    }

    /// Where the values of a `terms` query are, when the request wants these.
    #[must_use]
    pub fn values(&self) -> Option<&Lookup> {
        match &self.wanted {
            Wanted::Values(lookup) => Some(lookup),
            _ => None,
        }
    }

    /// Whether it is in a feature store, which every search may use, whoever may read the store.
    #[must_use]
    pub const fn is_of_store(&self) -> bool {
        matches!(self.wanted, Wanted::Features(_))
    }

    /// What to ask `_termvectors` for, when the request wants the words of the document.
    #[must_use]
    pub fn words(&self) -> Option<&Request> {
        match &self.wanted {
            Wanted::Words(request) => Some(request),
            _ => None,
        }
    }

    /// What the request wants of the document that `answer`, that of a `GET`, shows.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a missing document, one in another version, or one without the shape.
    pub fn found_in(&self, answer: &Value) -> Result<Value, IndexError> {
        let source = answer.get("_source");
        match &self.wanted {
            Wanted::Shape(_) if source.is_none() && answer["found"] == true => {
                let id = &self.id;
                Err(IndexError::illegal_argument(format!(
                    "Shape with ID [{id}] source disabled"
                )))
            }
            Wanted::Shape(path) => self.shape_in(source, path),
            Wanted::Words(_) => Ok(words_in(self, answer)),
            Wanted::Values(lookup) => Ok(lookup.values_in(answer).into()),
            Wanted::Features(wanted) => source.cloned().ok_or_else(|| wanted.unknown()),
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

impl Lookup {
    /// The values in `document`, a hit or the answer of a `GET`; none when there is no such document.
    #[must_use]
    pub fn values_in(&self, document: &Value) -> Vec<Value> {
        let source = document.get("_source").and_then(Value::as_object);
        source.map_or_else(Vec::new, |source| values::exactly_at(source, &self.path))
    }
}

/// The words that `answer`, that of `_termvectors`, tells of the document at `place`.
fn words_in(place: &Place, answer: &Value) -> Value {
    let found = more_like_this::items::found(answer).map(|(index, words)| {
        // The search asks for it by the name that the request has.
        let index = if place.index.is_empty() {
            index
        } else {
            String::new()
        };
        (index, words)
    });
    Value::Object(found.into_iter().collect())
}

/// Whether `body`, a request, may name a document.
#[must_use]
pub fn may_be_in(body: &[u8]) -> bool {
    let has = |name: &str| {
        body.windows(name.len())
            .any(|window| window == name.as_bytes())
    };
    has(PARAM) || has(PERCOLATE) || has(LIKE) || has(stored::NAME) || has(TERMS) && has("path")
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
                } else if param.name == stored::NAME
                    && let Some(place) = Place::of_features(&param.value)
                {
                    out.push(place);
                } else if param.name == LIKE {
                    let params = param.value.fields().unwrap_or_default().iter();
                    let likes = params.filter(|param| ["like", "unlike"].contains(&&*param.name));
                    let documents = likes.flat_map(|like| more_like_this::listed(&like.value));
                    out.extend(documents.filter_map(Place::of_liked));
                } else if param.name == TERMS {
                    for field in param.value.fields().unwrap_or_default() {
                        match Place::of_values(&field.value) {
                            Some(place) => out.push(place),
                            None => collect(&field.value, out),
                        }
                    }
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
                Err(error) => (REFUSED, told(error)),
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

const NOT_HERE: &str = " is not supported here by Edgewit";

/// The error of a query that names a document which nobody read, as it is not part of a search.
pub(in crate::search) fn unread(what: &str) -> IndexError {
    IndexError::illegal_argument(format!("{what}{NOT_HERE}")).of_read()
}

/// Whether `error` says only that a query is still to be read or to be given its model. That is done for a search on its
/// way to an index, so what makes the search of a template lets it pass.
#[must_use]
pub fn is_still_to_come(error: &IndexError) -> bool {
    // A `bool` says which of its lists it is in, and keeps the error of the query as the cause.
    let mut causes = std::iter::successors(Some(error), |error| {
        error.detail.as_ref()?.caused_by.as_ref()
    });
    causes.any(|error| {
        error.reason.ends_with(NOT_HERE) || error.reason.starts_with(crate::search::neural::INVALID)
    })
}

/// The type of `error` and its reason, then the index that it names with its uuid and `resource.type`, if any.
fn told(error: &IndexError) -> Value {
    let mut told = vec![error.kind.as_str(), &error.reason];
    if let Some(index) = &error.index {
        let uuid = error.index_uuid.as_deref().unwrap_or_default();
        told.extend([index, uuid]);
        told.extend(error.resource_type.map(ResourceType::as_str));
    }
    json!(told)
}

/// The error that [`fill`] wrote.
pub(in crate::search) fn refusal(value: &Value) -> IndexError {
    let part = |at: usize| value.get(at).and_then(Value::as_str).unwrap_or_default();
    let kinds = [
        ErrorKind::ResourceNotFoundException,
        ErrorKind::VersionConflictEngineException,
        ErrorKind::IllegalStateException,
        ErrorKind::IndexNotFoundException,
        ErrorKind::IndexClosedException,
        ErrorKind::SecurityException,
        ErrorKind::ActionRequestValidationException,
    ];
    let kind = kinds.into_iter().find(|kind| kind.as_str() == part(0));
    let kind = kind.unwrap_or(ErrorKind::IllegalArgumentException);
    let named = |at: usize| Some(part(at).to_owned()).filter(|name| !name.is_empty());
    IndexError {
        index: named(2),
        index_uuid: named(3),
        resource_type: ResourceType::named(part(4)),
        ..IndexError::of_kind(kind, part(1)).of_read()
    }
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
                on: Surface::Globe,
                right: true,
                coerce: true,
                ignore_z: true,
            };
            shape::read(&found.value.to_value(), how).map(Some)
        }
        (Some(_), None) => Err(unread("[geo_shape] with an [indexed_shape]")),
    }
}
