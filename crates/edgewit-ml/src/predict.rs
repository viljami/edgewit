//! One call of `_predict`: the requests that the model server gets for it, and what their answers mean.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::{
    Refusal,
    agent::INTERFACE,
    connector::Connector,
    fields::{Fields, list, object, text, texts},
    jsonpath::Path,
    post,
    pre::{self, Input},
    similarity::Call,
    template::{body, escaped, fill, quoted},
    tensor::{Output, Tensor},
};

type Texts = BTreeMap<String, String>;

/// The parameter that names values that are not to be escaped, with commas between them.
const RAW: &str = "no_escape_params";

/// The parameter with the path to the part of the answer that is wanted.
const FILTER: &str = "response_filter";

/// The parameter with the number of texts that go into one request.
const STEP: &str = "input_docs_processed_step_size";

/// Parameters that change what a call does, which Edgewit does not follow.
const UNSUPPORTED: [&str; 2] = ["input_processors", "output_processors"];

/// What `body` brings, for a call that names `algorithm`.
///
/// # Errors
///
/// The algorithm is none that a model over the network can stand for, or something is missing.
pub fn input(algorithm: &str, body: &Value) -> Result<Input, Refusal> {
    let fields = object(body, "predict")?;
    let docs =
        |fields: &Fields| list(fields, "text_docs").map(|docs| docs.unwrap_or_default().to_vec());
    match algorithm.to_uppercase().as_str() {
        "REMOTE" => {
            if let Some(other) =
                text(fields, "action_type")?.filter(|name| !name.eq_ignore_ascii_case("predict"))
            {
                return Err(Refusal::bad(format!(
                    "[action_type] {other} is not supported by Edgewit"
                )));
            }
            Ok(Input::Parameters(
                texts(fields, "parameters")?.unwrap_or_default(),
            ))
        }
        "TEXT_EMBEDDING" | "SPARSE_ENCODING" | "SPARSE_TOKENIZE" => {
            let docs = docs(fields)?;
            if docs.is_empty() {
                return Err(Refusal::bad("Empty text docs"));
            }
            Ok(Input::Docs(docs))
        }
        "TEXT_SIMILARITY" => {
            let Call { query, texts } = Call::read(body)?;
            Ok(similarity(query, texts))
        }
        _ => Err(Refusal {
            status: 404,
            ..Refusal::bad("Wrong function name")
        }),
    }
}

/// Texts to compare with a query.
#[must_use]
pub fn similarity(query: String, texts: Vec<String>) -> Input {
    let docs = texts.into_iter().map(Value::from).collect();
    Input::Similarity { query, docs }
}

/// A request for a model server.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub url: String,
    /// With the credential filled in.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

/// The requests of a call, and how to read what they bring.
#[derive(Debug)]
pub struct Plan {
    pub requests: Vec<Request>,
    post: Option<String>,
    filter: Option<String>,
    /// What the model calls the way in which it is asked.
    pub(crate) interface: Option<String>,
}

/// What `connector` asks its server for `input`.
///
/// # Errors
///
/// A parameter is missing, or the input is not what the connector takes.
pub fn plan(connector: &Connector, input: &Input) -> Result<Plan, Refusal> {
    let action = connector.predict()?;
    let mut requests = Vec::new();
    let (mut filter, mut interface) = (None, None);
    for part in parts(connector, input)? {
        let parameters = parameters(connector, &part)?;
        if let Some(name) = UNSUPPORTED
            .iter()
            .find(|name| parameters.contains_key(**name))
        {
            return Err(Refusal::bad(format!(
                "[{name}] is not supported by Edgewit"
            )));
        }
        let body = match &action.request_body {
            Some(template) => body(template, &parameters)?,
            None => parameters.get("http_body").cloned().unwrap_or_default(),
        };
        if body.is_empty() && action.method.eq_ignore_ascii_case("POST") {
            return Err(Refusal::bad(
                "Content length is 0. Aborting request to remote model",
            ));
        }
        let mut headers = Vec::new();
        for (name, value) in action.headers.iter().flatten() {
            // The credential goes in first, so that nothing a call brings is read as a placeholder of it.
            let value = fill(value, "credential", &connector.credential)?;
            let value = fill(&value, "parameters", &parameters)?;
            if value.contains("${parameters.") {
                return Err(Refusal::bad(format!(
                    "Header '{name}' contains unresolved placeholder. Required parameter is missing."
                )));
            }
            headers.push((name.clone(), value));
        }
        requests.push(Request {
            method: action.method.to_uppercase(),
            url: fill(&action.url, "parameters", &parameters)?,
            headers,
            body,
        });
        filter = parameters.get(FILTER).cloned();
        interface = parameters.get(INTERFACE).cloned();
    }
    Ok(Plan {
        requests,
        post: action.post_process_function.clone(),
        filter,
        interface,
    })
}

/// `input` in the parts that each get a request of their own.
fn parts(connector: &Connector, input: &Input) -> Result<Vec<Input>, Refusal> {
    let Input::Docs(docs) = input else {
        return Ok(vec![input.clone()]);
    };
    let function = connector.predict()?.pre_process_function.as_deref();
    let size = match connector.parameters.get(STEP) {
        Some(written) => {
            let size = written.parse::<usize>().ok().filter(|size| *size > 0);
            size.ok_or_else(|| {
                Refusal::bad(format!(
                    "Invalid parameter: {STEP}. It must be positive integer."
                ))
            })?
        }
        None if function == Some(pre::ONE_BY_ONE) => 1,
        None => docs.len().max(1),
    };
    Ok(docs
        .chunks(size)
        .map(|docs| Input::Docs(docs.to_vec()))
        .collect())
}

/// What follows a name in a parameter that has its value as text.
const AS_TEXT: &str = ".toString()";

/// The parameters of the connector, and over them those of the call.
fn parameters(connector: &Connector, input: &Input) -> Result<Texts, Refusal> {
    let function = connector.predict()?.pre_process_function.as_deref();
    let brought = match (function, input) {
        (Some(function), input) => pre::run(function, input)?,
        (None, Input::Parameters(parameters)) => parameters.clone(),
        (None, Input::Docs(_)) => pre::run(pre::DEFAULT, input)?,
        (None, Input::Similarity { .. }) => {
            return Err(Refusal::bad(
                "pre_process_function not defined in connector",
            ));
        }
    };
    let raw = brought.get(RAW).cloned().unwrap_or_default();
    let is_raw = |name: &str| raw.split(',').any(|known| known.trim() == name);
    let mut parameters = connector.parameters.clone();
    let mut plain = parameters.clone();
    plain.extend(brought.clone());
    for (name, value) in brought {
        let value = if is_raw(&name) {
            value
        } else {
            escaped(&value)
        };
        parameters.insert(name, value);
    }
    for name in as_text(&parameters) {
        if let Some(value) = plain.get(&name) {
            parameters.insert(format!("{name}{AS_TEXT}"), quoted(value));
        }
    }
    Ok(parameters)
}

/// The names of the values that `parameters` have in them as `${parameters.name.toString()}`: as text, lists and objects
/// too.
fn as_text(parameters: &Texts) -> Vec<String> {
    let parts = parameters
        .values()
        .flat_map(|value| value.split("${parameters.").skip(1));
    let names = parts.filter_map(|rest| rest.split_once('}')?.0.strip_suffix(AS_TEXT));
    names.map(str::to_owned).collect()
}

impl Plan {
    /// What `body`, the answer of the server with `status`, means.
    ///
    /// # Errors
    ///
    /// The server refused the request, or its answer is not what the connector expects.
    pub fn read(&self, status: u16, body: &[u8]) -> Result<Output, Refusal> {
        let text = String::from_utf8_lossy(body);
        let is_blank = text.trim().is_empty();
        if !(200..=300).contains(&status) {
            return Err(Refusal::status(
                status,
                if is_blank {
                    format!("Remote service returned error status {status} with empty body")
                } else {
                    format!("Error from remote service: {text}")
                },
            ));
        }
        if is_blank {
            return Err(Refusal::status(
                502,
                "Remote service returned empty response body",
            ));
        }
        let answer: Value = serde_json::from_slice(body)
            .map_err(|err| Refusal::bad(format!("Invalid JSON format: {err}")))?;
        let filter = self.filter.as_deref();
        let tensors = match (&self.post, filter) {
            (Some(function), filter) => post::run(function, filter, &answer)?,
            (None, None) => vec![Tensor::response(answer)],
            (None, Some(filter)) => {
                let found = Path::parse(filter)?.read(&answer);
                let found = found.filter(|found| !found.is_null());
                vec![Tensor::response(found.unwrap_or(answer))]
            }
        };
        Ok(Output {
            tensors,
            status: Some(status),
        })
    }
}

#[cfg(test)]
mod tests;
