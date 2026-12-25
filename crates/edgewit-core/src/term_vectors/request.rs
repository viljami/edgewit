//! What a request for the words of documents asks: the body of `_termvectors` and of `_mtermvectors`. Names and errors are
//! those of OpenSearch's `TermVectorsRequest` and `MultiTermVectorsRequest`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Kind, Node},
};

pub use super::best::Filter;

/// Which places of a word are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Places {
    pub positions: bool,
    pub offsets: bool,
    /// The bytes that a filter put with the word.
    pub payloads: bool,
}

/// Which counts are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    /// `field_statistics`.
    pub of_fields: bool,
    /// `term_statistics`.
    pub of_words: bool,
}

/// What is asked of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// Names and patterns. `None`: the fields that keep their words.
    pub fields: Option<Vec<String>>,
    pub places: Places,
    pub counts: Counts,
    /// The analyzer that splits a field in place of its own.
    pub analyzers: BTreeMap<String, String>,
    pub filter: Option<Filter>,
    /// A document that is only in the request.
    pub document: Option<Map<String, Value>>,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            fields: None,
            places: Places {
                positions: true,
                offsets: true,
                payloads: true,
            },
            counts: Counts {
                of_fields: true,
                of_words: false,
            },
            analyzers: BTreeMap::new(),
            filter: None,
            document: None,
        }
    }
}

/// What is asked, and of which document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    pub index: Option<String>,
    pub id: Option<String>,
    pub routing: Option<String>,
    pub version: Option<i64>,
    pub version_type: Option<String>,
    pub asked: Asked,
}

fn refused(reason: impl std::fmt::Display) -> IndexError {
    IndexError::parse(format!("failed to parse term vectors request. {reason}"))
}

impl Request {
    /// Reads `body`, an object, over what is asked already.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a name it does not know and a value of another type.
    pub fn read(&mut self, body: &Node) -> Result<(), IndexError> {
        for field in body.fields().unwrap_or_default() {
            let (name, value) = (field.name.as_str(), &field.value);
            let asked = &mut self.asked;
            match name {
                "fields" => {
                    let Kind::Array(names) = &value.kind else {
                        return Err(refused("field [fields] must be an array"));
                    };
                    let names = names.iter().map(text).collect::<Result<Vec<_>, _>>()?;
                    if !names.is_empty() {
                        asked.fields = Some(names);
                    }
                }
                "offsets" => asked.places.offsets = flag(value)?,
                "positions" => asked.places.positions = flag(value)?,
                "payloads" => asked.places.payloads = flag(value)?,
                "term_statistics" | "termStatistics" => asked.counts.of_words = flag(value)?,
                "field_statistics" | "fieldStatistics" => asked.counts.of_fields = flag(value)?,
                "dfs" => {
                    return Err(IndexError::illegal_argument(
                        "distributed frequencies is not supported anymore for term vectors",
                    ));
                }
                "per_field_analyzer" | "perFieldAnalyzer" => asked.analyzers = analyzers(value)?,
                "filter" => asked.filter = Some(filter(value)?),
                "_index" => self.index = Some(text(value)?),
                "_id" => {
                    if asked.document.is_some() {
                        return Err(both());
                    }
                    self.id = Some(text(value)?);
                }
                "doc" => {
                    if self.id.is_some() {
                        return Err(both());
                    }
                    let Value::Object(document) = value.to_value() else {
                        return Err(refused("field [doc] must be an object"));
                    };
                    asked.document = Some(document);
                }
                "routing" => self.routing = Some(text(value)?),
                "version" => self.version = Some(whole(value, "long")?),
                "version_type" => self.version_type = Some(text(value)?),
                _ => return Err(refused(format!("unknown field [{name}]"))),
            }
        }
        Ok(())
    }

    /// What keeps it from being run, as OpenSearch's validation says it.
    fn missing(&self) -> Vec<String> {
        let parts = [
            (self.index.is_none(), "index is missing"),
            (
                self.id.is_none() && self.asked.document.is_none(),
                "id or doc is missing",
            ),
        ];
        let missing = parts.into_iter().filter(|(is_missing, _)| *is_missing);
        missing.map(|(_, what)| what.to_owned()).collect()
    }

    /// # Errors
    ///
    /// `action_request_validation_exception` for one that names no document.
    pub fn validate(&self) -> Result<(), IndexError> {
        let missing = self.missing();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(IndexError::validations(&missing))
        }
    }
}

/// The requests of the `body` of a `_mtermvectors`, each over what `parameters` ask up to it, and those for `ids`.
///
/// # Errors
///
/// OpenSearch's for a body it refuses, and for a request that names no document.
pub fn several(
    mut parameters: Request,
    ids: impl IntoIterator<Item = String>,
    body: Option<&Node>,
) -> Result<Vec<Request>, IndexError> {
    let mut ids: BTreeSet<String> = ids.into_iter().collect();
    let mut requests = Vec::new();
    for field in body.and_then(Node::fields).unwrap_or_default() {
        let name = field.name.as_str();
        match (&field.value.kind, name) {
            (Kind::Array(documents), "docs") => {
                for document in documents {
                    if document.fields().is_none() {
                        return Err(IndexError::illegal_argument(
                            "docs array element should include an object",
                        ));
                    }
                    let mut request = parameters.clone();
                    request.read(document)?;
                    requests.push(request);
                }
            }
            (Kind::Array(given), "ids") => {
                for id in given {
                    ids.insert(text(id).map_err(|_| {
                        IndexError::illegal_argument("ids array element should only contain ids")
                    })?);
                }
            }
            (Kind::Object(_), "parameters") => parameters.read(&field.value)?,
            (Kind::Array(_), _) => {
                return Err(IndexError::parse(format!(
                    "no parameter named [{name}] and type ARRAY"
                )));
            }
            (Kind::Object(_), _) => {
                return Err(IndexError::parse(format!(
                    "no parameter named [{name}] and type OBJECT"
                )));
            }
            _ => {
                return Err(IndexError::parse(format!(
                    "_mtermvectors: Parameter [{name}] not supported"
                )));
            }
        }
    }
    requests.extend(ids.into_iter().map(|id| Request {
        id: Some(id),
        ..parameters.clone()
    }));
    if requests.is_empty() {
        return Err(IndexError::validation(
            "multi term vectors: no documents requested",
        ));
    }
    let mut failures = Vec::new();
    for (at, request) in requests.iter().enumerate() {
        let missing = request.missing();
        if !missing.is_empty() {
            failures.extend(missing);
            failures.push(format!("at multi term vectors for doc {at}"));
        }
    }
    if failures.is_empty() {
        Ok(requests)
    } else {
        Err(IndexError::validations(&failures))
    }
}

impl Asked {
    /// The body that asks for this.
    #[must_use]
    pub fn body(&self) -> Value {
        let mut body = json!({
            "positions": self.places.positions,
            "offsets": self.places.offsets,
            "payloads": self.places.payloads,
            "field_statistics": self.counts.of_fields,
            "term_statistics": self.counts.of_words,
            "per_field_analyzer": self.analyzers,
        });
        if let Some(fields) = &self.fields {
            body["fields"] = json!(fields);
        }
        if let Some(filter) = &self.filter {
            body["filter"] = json!({
                "max_num_terms": filter.max_num_terms,
                "min_term_freq": filter.min_term_freq,
                "max_term_freq": filter.max_term_freq,
                "min_doc_freq": filter.min_doc_freq,
                "max_doc_freq": filter.max_doc_freq,
                "min_word_length": filter.min_word_length,
                "max_word_length": filter.max_word_length,
            });
        }
        if let Some(document) = &self.document {
            body["doc"] = Value::Object(document.clone());
        }
        body
    }
}

fn both() -> IndexError {
    refused("either [id] or [doc] can be specified, but not both!")
}

/// A value that is no object and no list, as text.
fn text(value: &Node) -> Result<String, IndexError> {
    match value.kind {
        Kind::Null | Kind::Array(_) | Kind::Object(_) => Err(IndexError::parsing(
            format!("Can't get text on a {}", value.token()),
            value.pos,
        )),
        _ => Ok(value.as_text()),
    }
}

fn flag(value: &Node) -> Result<bool, IndexError> {
    let given = text(value)?;
    given.parse().map_err(|_| {
        let reason = format!("Current token ({}) not of boolean type", value.token());
        IndexError::of(ErrorKind::InputCoercionException, reason)
    })
}

/// A whole number, also one in a string.
fn whole<T: std::str::FromStr>(value: &Node, kind: &str) -> Result<T, IndexError> {
    let given = text(value)?;
    given.parse().map_err(|_| {
        let reason = format!("Current token ({}) not of {kind} type", value.token());
        IndexError::of(ErrorKind::InputCoercionException, reason)
    })
}

/// The analyzers of a `per_field_analyzer`, by field.
///
/// # Errors
///
/// OpenSearch's for a value that is no object of texts.
pub fn analyzers(value: &Node) -> Result<BTreeMap<String, String>, IndexError> {
    let Some(fields) = value.fields() else {
        return Err(refused("field [per_field_analyzer] must be an object"));
    };
    let read = |field: &crate::json_tree::Field| match field.value.as_str() {
        Some(name) => Ok((field.name.clone(), name.to_owned())),
        None => Err(IndexError::parse(format!(
            "expecting the analyzer at [{}] to be a String, but found [{}] instead",
            field.name,
            java_class(&field.value)
        ))),
    };
    fields.iter().map(read).collect()
}

/// How Java names what OpenSearch reads `value` into.
fn java_class(value: &Node) -> &'static str {
    match &value.kind {
        Kind::Null => "null",
        Kind::Bool(_) => "class java.lang.Boolean",
        Kind::String(_) => "class java.lang.String",
        Kind::Array(_) => "class java.util.ArrayList",
        Kind::Object(_) => "class java.util.HashMap",
        Kind::Number(_) => match value.as_text() {
            text if text.parse::<i32>().is_ok() => "class java.lang.Integer",
            text if text.parse::<i64>().is_ok() => "class java.lang.Long",
            _ => "class java.lang.Double",
        },
    }
}

fn filter(value: &Node) -> Result<Filter, IndexError> {
    let Some(fields) = value.fields() else {
        return Err(refused("field [filter] must be an object"));
    };
    let mut filter = Filter::default();
    for field in fields {
        let slot = match field.name.as_str() {
            "max_num_terms" => &mut filter.max_num_terms,
            "min_term_freq" => &mut filter.min_term_freq,
            "max_term_freq" => &mut filter.max_term_freq,
            "min_doc_freq" => &mut filter.min_doc_freq,
            "max_doc_freq" => &mut filter.max_doc_freq,
            "min_word_length" => &mut filter.min_word_length,
            "max_word_length" => &mut filter.max_word_length,
            name => {
                return Err(refused(format!(
                    "the field [{name}] is not valid for filter parameter for term vector request"
                )));
            }
        };
        *slot = whole(&field.value, "int")?;
    }
    if filter.max_num_terms < 1 {
        return Err(refused("[max_num_terms] must be above 0"));
    }
    Ok(filter)
}

#[cfg(test)]
mod tests;
