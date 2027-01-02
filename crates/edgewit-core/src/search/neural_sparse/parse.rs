//! Reads a `neural_sparse` query.

use super::{
    NAME, NeuralSparse,
    part::{self, Part},
};
use crate::{
    error::{ErrorKind, IndexError},
    java_hash, java_number,
    json_tree::{Field, Kind, Node, Pos},
    prune::Words,
    search::{
        neural, params,
        query::{self, Bool, Query, not_negative, object},
        shape_query::indexed,
    },
};

/// Parses a `neural_sparse` query whose words are there, or that finds them on its own. One for a model is still there
/// when the server did not ask it: the query was refused, or is not part of a search.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for what is no such query, its `illegal_argument_exception` for one without words and
/// text or with an empty parameter, and why no model was asked.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    if let Some(refused) = neural::refused(body) {
        return Err(refused);
    }
    let mut query = given(body)?;
    if query.asks().is_some() {
        return Err(indexed::unread(NAME));
    }
    let Some(filter) = query.filter.take() else {
        return Ok(Query::NeuralSparse(query));
    };
    let boost = std::mem::replace(&mut query.boost, 1.0);
    Ok(Query::Bool(Bool {
        should: vec![Query::NeuralSparse(query)],
        filter: vec![*filter],
        boost,
        ..Bool::default()
    }))
}

/// The query `body` as it is given, which may need a model.
///
/// # Errors
///
/// Those of [`parse`] for a wrong one.
pub fn given(body: &Node) -> Result<NeuralSparse, IndexError> {
    let fields = object(NAME, body)?;
    let several = |first: &str, second: &str, pos| {
        let why = format!(
            "[{NAME}] query doesn't support multiple fields, found [{first}] and [{second}]"
        );
        Err(IndexError::parsing(why, pos))
    };
    let [field, rest @ ..] = fields else {
        return several(NAME, "null", body.end);
    };
    let mut query = NeuralSparse {
        field: field.name.clone(),
        boost: 1.0,
        ..NeuralSparse::default()
    };
    query.take_all(&field.value, rest)?;
    if let (Kind::Object(_), [second, ..]) = (&field.value.kind, rest) {
        return several(&field.name, &second.name, second.pos);
    }
    check(&query).map_err(|refused| match field.value.kind {
        Kind::Object(_) => refused.read_at(body.end),
        _ => refused,
    })?;
    Ok(query)
}

/// Checks that `query` says what to search for.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for one without words and text, or with two ways to find words.
pub fn check(query: &NeuralSparse) -> Result<(), IndexError> {
    let refused = |why: String| Err(IndexError::illegal_argument(why));
    if query.words.is_none() && query.text.is_none() {
        return refused(format!(
            "either query_text field or query_tokens field must be provided for [{NAME}] query"
        ));
    }
    for (name, given) in [
        ("query_text", &query.text),
        ("model_id", &query.model),
        ("analyzer", &query.analyzer),
    ] {
        if given.as_ref().is_some_and(String::is_empty) {
            return refused(format!("{name} field can not be empty"));
        }
    }
    let is_blank = |text: &str| text.trim().is_empty();
    match (query.asks(), &query.analyzer) {
        (Some(model), Some(analyzer)) => refused(format!(
            "Cannot use both [model_id: {model}] and [analyzer: {analyzer}] for neural sparse query tokenization. Specify \
             only one tokenization method. These parameters can be set either in the query or through the \
             neural_query_enricher search processor."
        ))
        // OpenSearch looks at this when the search is read, so no query around this one says where it is.
        .map_err(IndexError::of_read),
        (Some(model), None) if is_blank(model) || query.text.as_deref().is_none_or(is_blank) => {
            refused("query_text and model_id cannot be null".to_owned())
        }
        _ => Ok(()),
    }
}

impl NeuralSparse {
    /// Reads the value of the field: its parameters. OpenSearch passes over a text or a number, and takes the `rest` beside
    /// the field for the parameters.
    fn take_all(&mut self, value: &Node, rest: &[Field]) -> Result<(), IndexError> {
        let mut read = |params: &[Field]| {
            let mut params = params.iter();
            params.try_for_each(|param| self.take(&param.name, &param.value))
        };
        match &value.kind {
            Kind::Object(params) => read(params),
            Kind::Array(items) => match items.first() {
                Some(first) => self.take("", first),
                None => Err(unknown_token("END_ARRAY", "", value.end)),
            },
            _ => read(rest),
        }
    }

    fn take(&mut self, name: &str, value: &Node) -> Result<(), IndexError> {
        match (name, &value.kind) {
            (part::PARAM, _) => self.part = Part::read(value),
            ("query_tokens", Kind::Object(given)) => self.words = Some(words(given)?),
            ("query_tokens", Kind::Null) => self.words = Some(Words::new()),
            ("query_tokens", Kind::Array(items)) => {
                without_words(items)?;
                self.words = Some(Words::new());
            }
            ("method_parameters", Kind::Object(params)) => {
                for (at, param) in params.iter().enumerate() {
                    let after = params.get(at + 1).map_or(value.end, |next| next.pos);
                    if let Some(filter) = method(param, after)? {
                        self.has_filter = true;
                        self.filter = Some(Box::new(filter));
                    }
                }
            }
            ("method_parameters", Kind::Null | Kind::Array(_)) => {
                let why = format!("[{NAME}] method_parameters must be an object");
                return Err(IndexError::parsing(why, value.pos));
            }
            (_, Kind::Null | Kind::Array(_) | Kind::Object(_)) => {
                return Err(unknown_token(value.token(), name, value.pos));
            }
            ("query_text", _) => self.text = Some(value.as_text()),
            ("model_id", _) => self.model = Some(value.as_text()),
            ("analyzer", _) => self.analyzer = Some(value.as_text()),
            ("boost", _) => {
                let boost = not_negative(NAME, number(value)?);
                self.boost = boost.map_err(|refused| refused.read_at(value.pos))?;
            }
            // It says what a word weighs at most in a document, which the index knows.
            ("max_token_score", _) => drop(number(value)?),
            ("_name", _) => {}
            _ => return Err(unsupported(name, value.pos)),
        }
        Ok(())
    }
}

/// The words and weights in `given`, in the order of the map that OpenSearch reads them into.
pub(in crate::search) fn words(given: &[Field]) -> Result<Words, IndexError> {
    let read = given
        .iter()
        .map(|word| Ok((word.name.clone(), number(&word.value)?)));
    let mut read = read.collect::<Result<Words, IndexError>>()?;
    java_hash::in_map_order(&mut read, |(word, _)| word);
    Ok(read)
}

/// Reads a list in place of the words, which gives OpenSearch none.
fn without_words(items: &[Node]) -> Result<(), IndexError> {
    items.iter().try_for_each(|item| match &item.kind {
        Kind::Array(items) => without_words(items),
        Kind::Object(given) => words(given).map(drop),
        Kind::Null => Ok(()),
        _ => Err(unsupported("query_tokens", item.pos)),
    })
}

/// Checks a setting of a search in a `sparse_vector` field, and gives the query of a filter. The others say how much of an
/// index is looked at, and Edgewit looks at all of it. OpenSearch looks for the query of a filter that is `null` in the token `after` it.
fn method(param: &Field, after: Pos) -> Result<Option<Query>, IndexError> {
    let Field { name, value, .. } = param;
    let positive = |is_positive: bool, kind: &str| {
        if is_positive {
            return Ok(None);
        }
        let why = format!("[{NAME}] {name} must be a positive {kind}");
        Err(IndexError::parsing(why, value.pos))
    };
    match (name.as_str(), &value.kind) {
        ("filter", Kind::Null) => Err(query::malformed(after)),
        ("filter", Kind::Array(_) | Kind::Object(_)) => query::parse(value).map(Some),
        (_, Kind::Null | Kind::Array(_) | Kind::Object(_)) => {
            Err(unknown_token(value.token(), name, value.pos))
        }
        ("top_n" | "k", _) => positive(whole(value)? > 0, "integer"),
        ("heap_factor", _) => positive(number(value)? > 0.0, "float"),
        _ => {
            let why = format!("[{NAME}] unknown field [{name}]");
            Err(IndexError::parsing(why, value.pos))
        }
    }
}

/// A number, or a text that holds one, as Java's `floatValue` reads it.
fn number(value: &Node) -> Result<f32, IndexError> {
    let token = match value.kind {
        Kind::Number(_) | Kind::String(_) => {
            let text = value.as_text();
            return java_number::parse_float(&text)
                .ok_or_else(|| java_number::refusal(&text).read_at(value.pos));
        }
        Kind::Bool(true) => "VALUE_TRUE",
        Kind::Bool(false) => "VALUE_FALSE",
        _ => value.token(),
    };
    let why = format!("Current token ({token}) not numeric, cannot use numeric value accessors");
    Err(coercion(why).read_at(value.pos))
}

/// A number without what is after its point, as Java's `intValue` reads it.
fn whole(value: &Node) -> Result<i32, IndexError> {
    number(value)?;
    let refused = |failed| match value.kind {
        Kind::Number(_) => {
            let (number, least, most) = (value.as_text(), i32::MIN, i32::MAX);
            coercion(format!(
                "Numeric value ({number}) out of range of `int` ({least} - {most})"
            ))
        }
        _ => failed,
    };
    params::number(value).map_err(|failed| refused(failed).read_at(value.pos))
}

fn coercion(why: String) -> IndexError {
    let error = IndexError::of(ErrorKind::InputCoercionException, why);
    let cause = error.clone();
    error.with_caused_by(cause)
}

fn unknown_token(token: &str, after: &str, pos: Pos) -> IndexError {
    let why = format!("[{NAME}] unknown token [{token}] after [{after}]");
    IndexError::parsing(why, pos)
}

fn unsupported(name: &str, pos: Pos) -> IndexError {
    let why = format!("[{NAME}] query does not support [{name}] field");
    IndexError::parsing(why, pos)
}

#[cfg(test)]
mod tests;
