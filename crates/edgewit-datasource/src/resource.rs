//! `_plugins/_directquery/_resources/{source}/…`: what a Prometheus server, its rules and its Alertmanager know.

use serde_json::{Value, json};

use crate::{
    Fault,
    answer::{data, labels},
    encoded,
    source::Part,
};

/// What a request asks a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub part: Part,
    /// Below the address of the part.
    pub path: String,
    reads: Reads,
}

/// What an answer is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Reads {
    Data,
    Labels,
    /// Rules, of one namespace or of all.
    Rules(Option<String>),
    Json,
    /// What a change says, as it is.
    Text,
    /// Nothing that says anything.
    Done,
}

impl Asked {
    fn of(part: Part, path: String, reads: Reads) -> Self {
        Self { part, path, reads }
    }

    /// A `GET` of `path`, what the request has behind `/_resources/{source}/`.
    ///
    /// # Errors
    ///
    /// A server has nothing of this name.
    pub fn read(path: &[&str]) -> Result<Self, Fault> {
        let of_server =
            |path: &str, reads| Self::of(Part::Queries, format!("/api/v1/{path}"), reads);
        let of_alerts =
            |path: &str| Self::of(Part::Alertmanager, format!("/api/v2/{path}"), Reads::Json);
        Ok(match path {
            ["api", "v1", "rules", namespace] => {
                let namespace = named(namespace, "Namespace")?;
                let path = format!("/api/v1/rules/{}", encoded(namespace));
                Self::of(Part::Ruler, path, Reads::Rules(Some(namespace.to_owned())))
            }
            ["api", "v1", "label", label, "values"] => {
                of_server(&format!("label/{}/values", encoded(label)), Reads::Labels)
            }
            ["api", "v1", kind] => match kind.to_lowercase().as_str() {
                "labels" => of_server("labels", Reads::Labels),
                "metadata" => of_server("metadata", Reads::Data),
                "series" => of_server("series", Reads::Data),
                "alerts" => of_server("alerts", Reads::Data),
                "rules" => Self::of(Part::Ruler, "/api/v1/rules".to_owned(), Reads::Rules(None)),
                _ => return Err(unknown(kind)),
            },
            ["alertmanager", "api", "v2", "alerts", "groups"] => of_alerts("alerts/groups"),
            ["alertmanager", "api", "v2", kind] => match kind.to_lowercase().as_str() {
                name @ ("alerts" | "receivers" | "silences" | "status") => of_alerts(name),
                _ => return Err(unknown(&format!("alertmanager_{kind}"))),
            },
            _ => return Err(unknown(&path.join("/"))),
        })
    }

    /// A `POST` of something new to `path`.
    ///
    /// # Errors
    ///
    /// Nothing of this name can be made.
    pub fn create(path: &[&str]) -> Result<Self, Fault> {
        match path {
            ["alertmanager", "api", "v2", kind] if kind.eq_ignore_ascii_case("silences") => {
                let path = "/api/v2/silences".to_owned();
                Ok(Self::of(Part::Alertmanager, path, Reads::Text))
            }
            ["alertmanager", "api", "v2", kind] => {
                Self::read(path)?;
                Err(Fault::bad(format!(
                    "Invalid prometheus resource type: ALERTMANAGER_{}",
                    kind.to_uppercase()
                )))
            }
            ["api", "v1", "rules", namespace] => {
                let path = format!("/api/v1/rules/{}", encoded(named(namespace, "Namespace")?));
                Ok(Self::of(Part::Ruler, path, Reads::Text))
            }
            _ => Err(unknown(&path.join("/"))),
        }
    }

    /// A `DELETE` of `path`.
    ///
    /// # Errors
    ///
    /// Nothing of this name can be removed.
    pub fn delete(path: &[&str]) -> Result<Self, Fault> {
        let of_rules = |path: String| Self::of(Part::Ruler, path, Reads::Text);
        match path {
            ["alertmanager", "api", "v2", "silence", id] => {
                let path = format!("/api/v2/silence/{}", encoded(id));
                Ok(Self::of(Part::Alertmanager, path, Reads::Done))
            }
            ["api", "v1", "rules", namespace] => {
                let namespace = encoded(named(namespace, "Namespace")?);
                Ok(of_rules(format!("/api/v1/rules/{namespace}")))
            }
            ["api", "v1", "rules", namespace, group] => {
                let namespace = encoded(named(namespace, "Namespace")?);
                let group = encoded(named(group, "Group name")?);
                Ok(of_rules(format!("/api/v1/rules/{namespace}/{group}")))
            }
            _ => Err(unknown(&path.join("/"))),
        }
    }

    /// What the request is answered with when the server answers `body` with `status`.
    ///
    /// # Errors
    ///
    /// The server refused the request, or answered something else.
    pub fn answer(&self, status: u16, body: &[u8]) -> Result<Value, Fault> {
        let is_fine = (200..300).contains(&status);
        let text = || String::from_utf8_lossy(body).into_owned();
        let whose = match self.part {
            Part::Queries => {
                // The plugin answers for the client here: what the server says of a request is not its own fault.
                let data = data(status, body).map_err(|fault| Fault {
                    status: 400,
                    ..fault
                })?;
                return Ok(json!({"data": match self.reads {
                    Reads::Labels => labels(&data).into(),
                    _ => data,
                }}));
            }
            Part::Ruler => "Ruler",
            Part::Alertmanager => "Alertmanager",
        };
        let wrong = |why: String| Fault {
            status: 400,
            ..Fault::of_server(why)
        };
        if !is_fine {
            return Err(wrong(format!(
                "{whose} request failed with code: {status}. Error details: {}",
                text()
            )));
        }
        let data = match &self.reads {
            Reads::Rules(namespace) => rules(body, namespace.as_deref()),
            Reads::Done => json!([DONE]),
            Reads::Text if body.is_empty() => json!([DONE]),
            Reads::Text => json!([text()]),
            _ => serde_json::from_slice(body)
                .map_err(|_| wrong(format!("{whose} returned unexpected body")))?,
        };
        Ok(json!({ "data": data }))
    }
}

/// What a change that the server says nothing about is answered with.
const DONE: &str = r#"{"status":"success"}"#;

/// `name`, which something must have.
fn named<'a>(name: &'a str, what: &str) -> Result<&'a str, Fault> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Fault::of_body(format!("{what} cannot be empty")));
    }
    Ok(name)
}

fn unknown(kind: &str) -> Fault {
    Fault::of_body(format!("Invalid resource type: {kind}"))
}

/// The groups of rules in `body`: Prometheus answers them in JSON, and the rulers of Cortex and its like in YAML, by
/// their namespaces or as the list of one.
fn rules(body: &[u8], namespace: Option<&str>) -> Value {
    let groups = |groups: Vec<Value>| json!({ "groups": groups });
    if let Ok(mut answer) = serde_json::from_slice::<Value>(body) {
        if answer["status"] == "success" && !answer["data"].is_null() {
            return answer["data"].take();
        }
        if answer.get("groups").is_some() {
            return answer;
        }
    }
    let text = String::from_utf8_lossy(body);
    let read: Value = serde_saphyr::from_str(&text).unwrap_or_default();
    let of = |mut group: Value, namespace: Option<&str>| {
        if let (Some(group), Some(namespace)) = (group.as_object_mut(), namespace) {
            group.insert("file".to_owned(), namespace.into());
        }
        group
    };
    match read {
        Value::Array(found) => groups(
            found
                .into_iter()
                .map(|group| of(group, namespace))
                .collect(),
        ),
        Value::Object(spaces) => {
            let found = spaces
                .into_iter()
                .filter_map(|(space, groups)| match groups {
                    Value::Array(groups) => Some((space, groups)),
                    _ => None,
                });
            groups(
                found
                    .flat_map(|(space, groups)| {
                        groups.into_iter().map(move |group| of(group, Some(&space)))
                    })
                    .collect(),
            )
        }
        _ => groups(Vec::new()),
    }
}

#[cfg(test)]
mod tests;
