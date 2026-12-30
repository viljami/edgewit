//! Stored scripts (ADR 0220): `PUT|POST|GET|DELETE /_scripts/{id}`. Edgewit stores the ones it can run, search templates in
//! mustache and scripts in painless (ADR 0486), in `<data_dir>/scripts.json`, which goes to every node with the other metadata files (ADR 0022).
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>

use std::{path::Path, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
    mustache::{Escape, Template},
    painless::{self, EXPRESSION, EXPRESSIONS, For, PAINLESS},
    search,
    template::store::Store,
};

/// Where the scripts are kept, under `data_dir`.
pub const FILE: &str = "scripts.json";

/// How long a script may be, in bytes: `script.max_size_in_bytes` as OpenSearch has it when nobody sets it.
pub const MAX_BYTES: usize = 65_535;

/// The language of search templates.
pub const MUSTACHE: &str = "mustache";

/// The option that says how a template writes its values, and what it is for a source given as an object.
pub(crate) const CONTENT_TYPE: &str = "content_type";
const JSON: &str = "application/json; charset=UTF-8";

/// The one of OpenSearch's script contexts that a mustache template is for.
const TEMPLATE_CONTEXT: &str = "template";
const OTHER_CONTEXTS: &[&str] = &[
    "aggregation_selector",
    "aggs",
    "aggs_combine",
    "aggs_init",
    "aggs_map",
    "aggs_reduce",
    "analysis",
    "bucket_aggregation",
    "context_aware_grouping",
    "derived_field",
    "field",
    "filter",
    "ingest",
    "interval",
    "moving-function",
    "number_sort",
    "painless_test",
    "processor_conditional",
    "ranklib",
    "score",
    "script_heuristic",
    "search",
    "similarity",
    "similarity_weight",
    "string_sort",
    "terms_set",
    "trigger",
    "update",
];

/// A stored script, as `GET /_scripts/{id}` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredScript {
    pub lang: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub options: Map<String, Value>,
}

impl StoredScript {
    /// Reads the body of `PUT /_scripts/{id}`.
    ///
    /// # Errors
    ///
    /// 400 for a body OpenSearch refuses, a script that is too long, and a language that Edgewit does not run.
    pub fn parse(id: &str, body: &[u8]) -> Result<Self, IndexError> {
        let script = Self::read(body)?;
        if id.contains('#') {
            return Err(IndexError::validation(
                "id cannot contain '#' for stored script",
            ));
        }
        check_size("stored", body.len(), id)?;
        if ![MUSTACHE, PAINLESS, EXPRESSION].contains(&script.lang.as_str()) {
            return Err(IndexError::illegal_argument(format!(
                "unable to put stored script with unsupported lang [{}]",
                script.lang
            )));
        }
        Ok(script)
    }

    fn read(body: &[u8]) -> Result<Self, IndexError> {
        let text = String::from_utf8_lossy(body);
        let node = search::request::first_value(&text)?
            .ok_or_else(|| IndexError::parse("request body is required"))?;
        let unexpected = |node: &Node, expected: &str| {
            let reason = format!("unexpected token [{}], expected [{expected}]", node.token());
            IndexError::parsing(reason, node.pos)
        };
        let fields = node.fields().ok_or_else(|| unexpected(&node, "{"))?;
        let Some(first) = fields.first() else {
            return Ok(Self {
                lang: MUSTACHE.to_owned(),
                source: String::new(),
                options: Map::new(),
            });
        };
        if first.name != "script" {
            let reason = format!("unexpected field [{}], expected [script]", first.name);
            return Err(IndexError::parsing(reason, first.pos));
        }
        let script = &first.value;
        Self::of(
            script
                .fields()
                .ok_or_else(|| unexpected(script, "{, <source>"))?,
        )
    }

    fn of(fields: &[Field]) -> Result<Self, IndexError> {
        let (mut lang, mut source, mut options) = (None, None, Map::new());
        for field in fields {
            match (field.name.as_str(), &field.value.kind) {
                ("lang", Kind::String(name)) => lang = Some(name.clone()),
                ("source" | "code", Kind::String(text)) => source = Some(text.clone()),
                ("source" | "code", Kind::Object(_)) => {
                    source = Some(field.value.to_text());
                    options.insert(CONTENT_TYPE.to_owned(), JSON.into());
                }
                ("options", Kind::Object(given)) => {
                    let given = given
                        .iter()
                        .map(|option| (option.name.clone(), option.value.as_text().into()));
                    options.extend(given);
                }
                ("lang" | "source" | "code" | "options", _) => {
                    return Err(unsupported("stored script source", field));
                }
                _ => {}
            }
        }
        let refused = |reason: &str| Err(IndexError::illegal_argument(reason));
        let Some(lang) = lang else {
            return refused("must specify lang for stored script");
        };
        if lang.is_empty() {
            return refused("lang cannot be empty");
        }
        let Some(source) = source else {
            return refused("must specify source for stored script");
        };
        if source.is_empty() && lang != MUSTACHE {
            return refused("source cannot be empty");
        }
        if options.keys().any(|name| name != CONTENT_TYPE) {
            let shown = crate::ingest::java::to_string(&Value::Object(options));
            return refused(&format!("illegal compiler options [{shown}] specified"));
        }
        Ok(Self {
            lang,
            source,
            options,
        })
    }

    /// Checks the script as one for `context`, as `PUT /_scripts/{id}/{context}` does.
    ///
    /// # Errors
    ///
    /// 400 for a context that there is not or that the language is not for, and for a script that does not compile.
    pub fn check(&self, id: &str, context: &str) -> Result<(), IndexError> {
        let wrapped = |cause: IndexError| {
            IndexError::illegal_argument(format!("failed to parse/compile stored script [{id}]"))
                .with_caused_by(cause)
        };
        let known = For::named(context);
        if self.lang == EXPRESSION {
            return match known {
                Some(context) if EXPRESSIONS.contains(&context) => {
                    painless::expression(&self.source).map(|_| ())
                }
                None if context != TEMPLATE_CONTEXT && !OTHER_CONTEXTS.contains(&context) => {
                    Err(wrapped(IndexError::illegal_argument(format!(
                        "Unknown context [{context}]"
                    ))))
                }
                _ => Err(wrapped(IndexError::illegal_argument(format!(
                    "expression engine does not know how to handle script context [{context}]"
                )))),
            };
        }
        if self.lang == PAINLESS {
            return match known {
                Some(context) => painless::compile(context, &self.source).map(|_| ()),
                None if context == TEMPLATE_CONTEXT || OTHER_CONTEXTS.contains(&context) => {
                    Err(wrapped(IndexError::illegal_argument(format!(
                        "Edgewit runs no painless scripts for the context [{context}]"
                    ))))
                }
                None => Err(wrapped(IndexError::illegal_argument(format!(
                    "Unknown context [{context}]"
                )))),
            };
        }
        if OTHER_CONTEXTS.contains(&context) {
            return Err(wrapped(IndexError::illegal_argument(format!(
                "mustache engine does not know how to handle context [{context}]"
            ))));
        }
        if context != TEMPLATE_CONTEXT {
            return Err(wrapped(IndexError::illegal_argument(format!(
                "Unknown context [{context}]"
            ))));
        }
        match self.template() {
            Err(error) if error.kind != ErrorKind::ScriptException => Err(wrapped(error)),
            checked => checked.map(|_| ()),
        }
    }

    /// The script as a template.
    ///
    /// # Errors
    ///
    /// Those of [`Template::parse`], and `illegal_argument_exception` for an unknown `content_type`.
    pub fn template(&self) -> Result<Template, IndexError> {
        if self.lang != MUSTACHE {
            let why = format!(
                "a search template is in [{MUSTACHE}], not in [{}]",
                self.lang
            );
            return Err(IndexError::illegal_argument(why));
        }
        let escape = match self.options.get(CONTENT_TYPE).and_then(Value::as_str) {
            None | Some(JSON | "application/json") => Escape::Json,
            Some("text/plain") => Escape::Plain,
            Some("application/x-www-form-urlencoded") => Escape::Url,
            Some(other) => {
                return Err(IndexError::illegal_argument(format!(
                    "No encoder found for MIME type [{other}]"
                )));
            }
        };
        Template::parse(&self.source, escape)
    }
}

/// Refuses a script of `bytes`, which is `inline` or `stored`, when it is too long.
///
/// # Errors
///
/// 400 `illegal_argument_exception`.
pub fn check_size(what: &str, bytes: usize, script: &str) -> Result<(), IndexError> {
    if bytes <= MAX_BYTES {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "exceeded max allowed {what} script size in bytes [{MAX_BYTES}] with size [{bytes}] for script [{script}]"
    )))
}

/// The error of `parser` for a field whose value is of the wrong type.
pub(crate) fn unsupported(parser: &str, field: &Field) -> IndexError {
    let (name, value) = (&field.name, &field.value);
    let what = format!("{name} doesn't support values of type: {}", value.token());
    IndexError::x_content(value.pos, parser, &what, None)
}

/// The stored scripts, by id.
#[derive(Debug)]
pub struct Scripts(Store<StoredScript>);

/// The stored scripts as an index has them at hand for a search. They are no part of what the index is.
#[derive(Debug, Clone, Default)]
pub struct Shelf(pub Option<Arc<Scripts>>);

impl PartialEq for Shelf {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Shelf {}

impl Scripts {
    /// The scripts in `data_dir`.
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self(Store::new(data_dir, FILE))
    }

    /// Stores `script` as `id`, in place of one of that id.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn put(&self, id: &str, script: StoredScript) -> Result<(), IndexError> {
        self.0.change(|scripts| {
            scripts.insert(id.to_owned(), script);
            Ok(())
        })
    }

    /// The script `id`.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the scripts cannot be read.
    pub fn get(&self, id: &str) -> Result<Option<StoredScript>, IndexError> {
        let mut guard = self.0.lock();
        Ok(self.0.loaded(&mut guard)?.get(id).cloned())
    }

    /// Every script, sorted by id.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the scripts cannot be read.
    pub fn all(&self) -> Result<Vec<(String, StoredScript)>, IndexError> {
        let mut guard = self.0.lock();
        let scripts = self.0.loaded(&mut guard)?;
        Ok(scripts
            .iter()
            .map(|(id, script)| (id.clone(), script.clone()))
            .collect())
    }

    /// Deletes the script `id`.
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` when there is none; `i_o_exception`.
    pub fn delete(&self, id: &str) -> Result<(), IndexError> {
        self.0.change(|scripts| match scripts.remove(id) {
            Some(_) => Ok(()),
            None => Err(IndexError::of(
                ErrorKind::ResourceNotFoundException,
                format!("stored script [{id}] does not exist and cannot be deleted"),
            )),
        })
    }

    /// Forgets the scripts in memory, so the next use reads their file again (ADR 0022).
    pub fn reload(&self) {
        self.0.reload();
    }
}

#[cfg(test)]
mod tests;
