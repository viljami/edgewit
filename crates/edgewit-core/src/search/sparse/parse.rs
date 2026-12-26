//! Reads a `neural_sparse` query, with the errors of OpenSearch's neural search plugin.

use super::{DEFAULT_ANALYZER, Sparse, Tokens};
use crate::{
    error::{ErrorKind, IndexError},
    java_hash, java_number,
    json_tree::{Field, Kind, Node, Pos},
    search::{
        params,
        query::{self, Query, not_negative, object},
    },
};

const NAME: &str = "neural_sparse";

/// The parameters of a query, as far as they are read.
#[derive(Default)]
struct Read {
    tokens: Option<Vec<(String, f32)>>,
    text: Option<String>,
    model: Option<String>,
    analyzer: Option<String>,
    is_filtered: bool,
    boost: Option<f32>,
}

/// Parses `{"neural_sparse": {"f": {"query_tokens": {"car": 1.5}}}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter, several fields and a value of the wrong kind, its
/// `illegal_argument_exception` for a query without tokens or text, and Edgewit's own for a `model_id` that would have to
/// make the tokens.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let fields = object(NAME, body)?;
    let mut read = Read::default();
    let field = match fields {
        [] => return Err(several(NAME, "null", body.end)),
        [field, rest @ ..] => {
            read.field(&field.value, rest)?;
            if let (Kind::Object(_), [second, ..]) = (&field.value.kind, rest) {
                return Err(several(&field.name, &second.name, second.pos));
            }
            field
        }
    };
    // Passing over a text, OpenSearch reads on to the end of the clause around the query.
    let mut end = body.end;
    if !matches!(field.value.kind, Kind::Object(_)) {
        end.col += 1;
    }
    Ok(Query::Sparse(Box::new(Sparse {
        field: field.name.clone(),
        boost: read.boost.unwrap_or(1.0),
        is_filtered: read.is_filtered,
        tokens: read.sought().map_err(|error| error.read_at(end))?,
    })))
}

fn several(first: &str, second: &str, pos: Pos) -> IndexError {
    let why =
        format!("[{NAME}] query doesn't support multiple fields, found [{first}] and [{second}]");
    IndexError::parsing(why, pos)
}

impl Read {
    /// The value of the field: its parameters. OpenSearch passes over a text or a number, and takes the `rest` beside the
    /// field for the parameters.
    fn field(&mut self, value: &Node, rest: &[Field]) -> Result<(), IndexError> {
        let mut read = |params: &[Field]| {
            let mut params = params.iter();
            params.try_for_each(|param| self.param(&param.name, &param.value))
        };
        match &value.kind {
            Kind::Object(params) => read(params),
            Kind::Array(items) => match items.first() {
                Some(first) => self.param("", first),
                None => Err(unknown_token("END_ARRAY", "", value.end)),
            },
            _ => read(rest),
        }
    }

    fn param(&mut self, name: &str, value: &Node) -> Result<(), IndexError> {
        match (name, &value.kind) {
            ("query_tokens", Kind::Object(tokens)) => self.tokens = Some(weights(tokens)?),
            ("query_tokens", Kind::Null) => self.tokens = Some(Vec::new()),
            ("query_tokens", Kind::Array(items)) => {
                without_tokens(items)?;
                self.tokens = Some(Vec::new());
            }
            ("method_parameters", Kind::Object(params)) => {
                for (at, param) in params.iter().enumerate() {
                    let after = params.get(at + 1).map_or(value.end, |next| next.pos);
                    self.is_filtered |= method(param, after)?;
                }
            }
            ("method_parameters", Kind::Null | Kind::Array(_)) => {
                let why = format!("[{NAME}] method_parameters must be an object");
                return Err(IndexError::parsing(why, value.pos));
            }
            (_, Kind::Null | Kind::Array(_) | Kind::Object(_)) => {
                return Err(unknown_token(value.token(), name, value.pos));
            }
            ("_name", _) => {}
            ("boost", _) => self.boost = Some(not_negative(NAME, weight(value)?)?),
            // Of no effect since OpenSearch 2.12.
            ("max_token_score", _) => drop(weight(value)?),
            ("query_text", _) => self.text = Some(value.as_text()),
            ("model_id", _) => self.model = Some(value.as_text()),
            ("analyzer", _) => self.analyzer = Some(value.as_text()),
            _ => return Err(unsupported(name, value.pos)),
        }
        Ok(())
    }

    /// What the query looks for.
    fn sought(self) -> Result<Tokens, IndexError> {
        let refused = |why: String| Err(IndexError::illegal_argument(why));
        if self.tokens.is_none() && self.text.is_none() {
            return refused(format!(
                "either query_text field or query_tokens field must be provided for [{NAME}] query"
            ));
        }
        for (name, value) in [
            ("query_text", &self.text),
            ("model_id", &self.model),
            ("analyzer", &self.analyzer),
        ] {
            if value.as_deref() == Some("") {
                return refused(format!("{name} field can not be empty"));
            }
        }
        if let Some(tokens) = self.tokens {
            return Ok(Tokens::Given(tokens));
        }
        let text = self.text.unwrap_or_default();
        match (self.model, self.analyzer) {
            (Some(model), Some(analyzer)) => refused(format!(
                "Cannot use both [model_id: {model}] and [analyzer: {analyzer}] for neural sparse query tokenization. \
                 Specify only one tokenization method. These parameters can be set either in the query or through the \
                 neural_query_enricher search processor."
            )),
            (Some(model), None) if text.trim().is_empty() || model.trim().is_empty() => {
                refused("query_text and model_id cannot be null".to_owned())
            }
            (Some(model), None) => refused(format!(
                "[{NAME}] cannot ask the model [{model}] for tokens: Edgewit takes them in [query_tokens], or makes them \
                 of [query_text] with an [analyzer]"
            )),
            (None, analyzer) => Ok(Tokens::Of {
                text,
                analyzer: analyzer.unwrap_or_else(|| DEFAULT_ANALYZER.to_owned()),
            }),
        }
    }
}

/// The weights of `tokens`, in the order of the map that OpenSearch reads them into.
fn weights(tokens: &[Field]) -> Result<Vec<(String, f32)>, IndexError> {
    let mut read = tokens
        .iter()
        .map(|token| Ok((token.name.clone(), weight(&token.value)?)))
        .collect::<Result<Vec<_>, IndexError>>()?;
    java_hash::in_map_order(&mut read, |(token, _)| token);
    Ok(read)
}

/// Reads a list in place of the tokens, which gives OpenSearch none.
fn without_tokens(items: &[Node]) -> Result<(), IndexError> {
    items.iter().try_for_each(|item| match &item.kind {
        Kind::Array(items) => without_tokens(items),
        Kind::Object(tokens) => weights(tokens).map(drop),
        Kind::Null => Ok(()),
        _ => Err(unsupported("query_tokens", item.pos)),
    })
}

/// Checks a parameter of the search for near vectors, which a `rank_features` field has no use for, and tells whether it is
/// a filter. OpenSearch looks for the query of one that is `null` in the token `after` it.
fn method(param: &Field, after: Pos) -> Result<bool, IndexError> {
    let Field { name, value, .. } = param;
    let positive = |is_positive: bool, kind: &str| {
        if is_positive {
            return Ok(false);
        }
        let why = format!("[{NAME}] {name} must be a positive {kind}");
        Err(IndexError::parsing(why, value.pos))
    };
    match (name.as_str(), &value.kind) {
        ("filter", Kind::Null) => Err(query::malformed(after)),
        ("filter", Kind::Array(_) | Kind::Object(_)) => query::parse(value).map(|_| true),
        (_, Kind::Null | Kind::Array(_) | Kind::Object(_)) => {
            Err(unknown_token(value.token(), name, value.pos))
        }
        ("k" | "top_n", _) => positive(whole(value)? > 0, "integer"),
        ("heap_factor", _) => positive(weight(value)? > 0.0, "float"),
        _ => {
            let why = format!("[{NAME}] unknown field [{name}]");
            Err(IndexError::parsing(why, value.pos))
        }
    }
}

/// A number, or a text that holds one, as Java's `floatValue` reads it.
fn weight(node: &Node) -> Result<f32, IndexError> {
    let read = match &node.kind {
        Kind::Number(_) | Kind::String(_) => {
            let text = node.as_text();
            java_number::parse_float(&text).ok_or_else(|| java_number::refusal(&text))
        }
        _ => {
            let token = match node.kind {
                Kind::Bool(true) => "VALUE_TRUE",
                Kind::Bool(false) => "VALUE_FALSE",
                _ => node.token(),
            };
            Err(coercion(format!(
                "Current token ({token}) not numeric, cannot use numeric value accessors"
            )))
        }
    };
    read.map_err(|error| error.read_at(node.pos))
}

/// A number without what is after its point, as Java's `intValue` reads it.
fn whole(node: &Node) -> Result<i32, IndexError> {
    weight(node)?;
    params::number(node).map_err(|failed| match node.kind {
        Kind::Number(_) => {
            let (number, least, most) = (node.as_text(), i32::MIN, i32::MAX);
            coercion(format!(
                "Numeric value ({number}) out of range of `int` ({least} - {most})"
            ))
        }
        _ => failed,
    })
}

fn coercion(why: String) -> IndexError {
    let error = IndexError::of_kind(ErrorKind::InputCoercionException, why);
    let cause = error.clone();
    error.with_caused_by(cause)
}

fn unknown_token(token: &str, after: &str, pos: Pos) -> IndexError {
    IndexError::parsing(
        format!("[{NAME}] unknown token [{token}] after [{after}]"),
        pos,
    )
}

fn unsupported(name: &str, pos: Pos) -> IndexError {
    IndexError::parsing(
        format!("[{NAME}] query does not support [{name}] field"),
        pos,
    )
}
