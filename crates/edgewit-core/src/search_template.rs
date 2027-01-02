//! Search templates (ADR 0220): what `_search/template`, `_render/template` and `_msearch/template` are asked for, and the
//! search that comes out.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search-template/>

use serde_json::{Map, Value};

use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node, Pos},
    mustache::{Escape, Limits, Template},
    scripts::{Scripts, check_size, unsupported},
    search::{
        request::{self, first_value},
        shape_query::indexed::is_still_to_come,
    },
    suggest,
};

const PARSER: &str = "search_template";

/// Where the template is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Script {
    Inline(String),
    /// The id of a stored script.
    Stored(String),
}

impl Script {
    /// The template, ready for values.
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` for a stored script that there is not, and those of [`Template::parse`].
    pub(crate) fn template(&self, scripts: &Scripts) -> Result<Template, IndexError> {
        match self {
            Self::Inline(source) => {
                check_size("inline", source.len(), source)?;
                Template::parse(source, Escape::Json)
            }
            Self::Stored(id) => scripts
                .get(id)?
                .ok_or_else(|| {
                    IndexError::of(
                        ErrorKind::ResourceNotFoundException,
                        format!("unable to find script [{id}] in cluster state"),
                    )
                })?
                .template(),
        }
    }
}

/// A request for a template with its values.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TemplateRequest {
    script: Option<Script>,
    params: Map<String, Value>,
    explain: bool,
    profile: bool,
    search_pipeline: Option<String>,
}

impl TemplateRequest {
    /// Reads a request's body.
    ///
    /// # Errors
    ///
    /// 400 for a body OpenSearch refuses.
    pub fn parse(body: &str) -> Result<Self, IndexError> {
        let node = first_value(body)?
            .ok_or_else(|| IndexError::parse("request body or source parameter is required"))?;
        let Some(fields) = node.fields() else {
            let what = format!("Expected START_OBJECT but was: {}", node.token());
            return Err(IndexError::x_content(node.pos, PARSER, &what, None));
        };
        let mut request = Self::default();
        for field in fields {
            request.read(field)?;
        }
        Ok(request)
    }

    fn read(&mut self, field: &Field) -> Result<(), IndexError> {
        match (field.name.as_str(), &field.value.kind) {
            ("id", Kind::String(id)) => self.script = Some(Script::Stored(id.clone())),
            ("source" | "inline" | "template", Kind::String(_) | Kind::Object(_)) => {
                self.script = Some(Script::Inline(field.value.as_text()));
            }
            ("params", Kind::Object(_)) => {
                if let Value::Object(params) = field.value.to_value() {
                    self.params = params;
                }
            }
            ("explain", Kind::Bool(_) | Kind::String(_)) => self.explain = flag(field)?,
            ("profile", Kind::Bool(_) | Kind::String(_)) => self.profile = flag(field)?,
            ("search_pipeline", Kind::String(name)) => self.search_pipeline = Some(name.clone()),
            ("search_pipeline", Kind::Null) => self.search_pipeline = None,
            (
                "id" | "source" | "inline" | "template" | "params" | "explain" | "profile"
                | "search_pipeline",
                _,
            ) => return Err(unsupported(PARSER, field)),
            (_, _) => {
                return Err(suggest::unknown_field(PARSER, field));
            }
        }
        Ok(())
    }

    /// This request for the stored script `id`, whatever its body names.
    #[must_use]
    pub fn of_stored(mut self, id: &str) -> Self {
        self.script = Some(Script::Stored(id.to_owned()));
        self
    }

    /// Whether the request names a template.
    #[must_use]
    pub const fn has_script(&self) -> bool {
        self.script.is_some()
    }

    /// Checks that the request has a template.
    ///
    /// # Errors
    ///
    /// 400 `action_request_validation_exception`.
    pub fn validate(&self) -> Result<(), IndexError> {
        match &self.script {
            None => Err(IndexError::validations(&[
                "template is missing".to_owned(),
                "template's script type is missing".to_owned(),
            ])),
            Some(Script::Inline(text) | Script::Stored(text)) if text.is_empty() => {
                Err(IndexError::validation("template is missing"))
            }
            Some(_) => Ok(()),
        }
    }

    /// The template with its values.
    ///
    /// # Errors
    ///
    /// Those of the script and of [`Template::render`].
    pub fn render(&self, scripts: &Scripts) -> Result<String, IndexError> {
        let Some(script) = &self.script else {
            return Ok(String::new());
        };
        let template = script.template(scripts)?;
        template.render(&Value::Object(self.params.clone()), Limits::SEARCH)
    }

    /// The body of the search that the template makes. `explain` and `profile` are this request's, whatever the template
    /// says.
    ///
    /// # Errors
    ///
    /// Those of [`Self::render`] and of a `_search` body.
    pub fn search(&self, scripts: &Scripts) -> Result<String, IndexError> {
        let text = self.render(scripts)?;
        let expected = |found: &str, pos: Pos| {
            IndexError::parsing(format!("Expected [START_OBJECT] but found [{found}]"), pos)
        };
        let Some(mut node) = first_value(&text)? else {
            return Err(expected("null", Pos { line: 1, col: 0 }));
        };
        if node.fields().is_none() {
            return Err(expected(node.token(), node.pos));
        }
        match request::search(Some(&node), None, None) {
            Err(wrong) if !is_still_to_come(&wrong) => return Err(wrong),
            _ => {}
        }
        let (pos, end) = (node.pos, node.end);
        if let Kind::Object(fields) = &mut node.kind {
            fields.retain(|field| !matches!(field.name.as_str(), "explain" | "profile"));
            if let Some(name) = &self.search_pipeline {
                fields.retain(|field| field.name != "search_pipeline");
                fields.push(Field {
                    pos,
                    name: "search_pipeline".to_owned(),
                    value: Node {
                        pos,
                        end,
                        kind: Kind::String(name.clone()),
                    },
                });
            }
            for (name, asked) in [("explain", self.explain), ("profile", self.profile)] {
                if asked {
                    fields.push(Field {
                        pos,
                        name: name.to_owned(),
                        value: Node {
                            pos,
                            end,
                            kind: Kind::Bool(true),
                        },
                    });
                }
            }
        }
        Ok(node.to_text())
    }
}

fn flag(field: &Field) -> Result<bool, IndexError> {
    let text = field.value.as_text();
    text.parse().map_err(|_| {
        let cause = IndexError::illegal_argument(format!(
            "Failed to parse value [{text}] as only [true] or [false] are allowed."
        ));
        let what = format!("failed to parse field [{}]", field.name);
        IndexError::x_content(field.value.pos, PARSER, &what, Some(cause))
    })
}

#[cfg(test)]
mod tests;
