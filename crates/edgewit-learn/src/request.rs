//! What a request to train an algorithm, or to ask what it learned, says.

use serde_json::{Map, Value};

use crate::{
    Fault,
    algorithm::{Algorithm, Parameters},
    frame::Frame,
};

/// Where the rows come from.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// They are in the request.
    Rows(Frame),
    /// They are the documents that `query`, the body of a search, finds in `indices`.
    Search { indices: Vec<String>, query: Value },
}

impl Input {
    /// What the tasks call it.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Rows(_) => "DATA_FRAME",
            Self::Search { .. } => "SEARCH_QUERY",
        }
    }

    fn read(fields: &Map<String, Value>) -> Result<Self, Fault> {
        if let Some(rows) = fields.get("input_data") {
            return Frame::read(rows).map(Self::Rows);
        }
        let indices = fields.get("input_index").map(names).transpose()?;
        let Some(query) = fields.get("input_query") else {
            let reason = "Validation Failed: 1: input data can't be null;";
            return Err(Fault::new(
                400,
                "action_request_validation_exception",
                reason,
            ));
        };
        if !query.is_object() {
            return Err(Fault::token("START_OBJECT", query));
        }
        let indices = indices.unwrap_or_default();
        if indices.is_empty() {
            return Err(Fault::argument("indices can't be empty"));
        }
        Ok(Self::Search {
            indices,
            query: query.clone(),
        })
    }
}

fn names(value: &Value) -> Result<Vec<String>, Fault> {
    let Value::Array(names) = value else {
        return Err(Fault::token("START_ARRAY", value));
    };
    let name = |name: &Value| {
        name.as_str()
            .map_or_else(|| name.to_string(), str::to_owned)
    };
    Ok(names.iter().map(name).collect())
}

/// A request that was read.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub parameters: Parameters,
    pub input: Input,
}

impl Request {
    /// The request for `algorithm` with this `body`. Rows in the request win over a search.
    ///
    /// # Errors
    ///
    /// It has no rows and no search, or a part of it is something else.
    pub fn read(algorithm: Algorithm, body: &Value) -> Result<Self, Fault> {
        let Value::Object(fields) = body else {
            return Err(Fault::token("START_OBJECT", body));
        };
        Ok(Self {
            parameters: Parameters::read(algorithm, fields.get("parameters"))?,
            input: Input::read(fields)?,
        })
    }
}

#[cfg(test)]
mod tests;
