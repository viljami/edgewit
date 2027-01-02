//! How a request defines a script: its text, or the id of a stored one, with its language and its values.

use std::sync::Arc;

use edgewit_painless::{Script, value::Value};
use serde_json::{Value as Json, json};

use crate::{
    error::{ErrorKind, IndexError},
    java_hash,
    json_tree::{Field, Kind, Node},
    object_shape::{Read, Shape, at},
    scripts::{CONTENT_TYPE, Scripts},
    search_template::Script as Template,
};

use super::{For, PAINLESS, compile, fixed, run};

const SCRIPT: Shape = Shape {
    name: "script",
    required: &[],
    optional: &[],
};

/// What the names of all that reads the clock or chance have in them.
const CHANGING: [&str; 8] = [
    "andom",
    "imeMillis",
    "nanoTime",
    "Date()",
    "Calendar",
    "shuffle",
    "Clock",
    "now",
];

/// Where the text of a script is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Text {
    Inline(String),
    /// The id of a stored script.
    Stored(String),
    /// A stored script that was found: its id and its text.
    Found(String, String),
}

/// A script as a request gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    text: Text,
    pub lang: String,
    /// The options for its compiler, as Java shows them: only a template has any.
    options: Option<String>,
    /// The values of the script, as JSON.
    params: String,
}

/// Reads the script of an `_update_by_query`, whose errors name no place, and whose unknown fields count for nothing, as in
/// OpenSearch.
///
/// # Errors
///
/// 400 for one that OpenSearch refuses.
pub fn read_loosely(node: &Node) -> Result<Option<Definition>, IndexError> {
    let fields = match &node.kind {
        Kind::Null => return Ok(None),
        Kind::String(_) => return read(node).map(Some).map_err(|why| *why.error),
        Kind::Object(fields) => fields,
        _ => {
            let why = "Script value should be a String or a Map";
            return Err(IndexError::illegal_argument(why));
        }
    };
    let must = |class: &str, name: &str| {
        IndexError::parse(format!("Value must be of type {class}: [{name}]"))
    };
    let (mut text, mut lang, mut params) = (None, None, None);
    for Field { name, value, .. } in fields {
        match (name.as_str(), &value.kind) {
            ("lang", Kind::String(name)) => lang = Some(name.clone()),
            ("params", Kind::Object(_)) => params = Some(value.to_text()),
            ("source" | "inline", Kind::String(source)) => {
                text = Some(Text::Inline(source.clone()));
            }
            ("id" | "stored", Kind::String(id)) => text = Some(Text::Stored(id.clone())),
            ("source" | "inline" | "id" | "stored", Kind::Null) => text = None,
            ("lang" | "source" | "inline" | "id" | "stored", kind) if *kind != Kind::Null => {
                return Err(must("String", name));
            }
            ("params" | "options", kind) if !matches!(kind, Kind::Null | Kind::Object(_)) => {
                return Err(must("Map", name));
            }
            _ => {}
        }
    }
    let Some(text) = text else {
        let why = "Expected one of [source] or [id] fields, but found none";
        return Err(IndexError::parse(why));
    };
    if matches!(text, Text::Stored(_)) && lang.is_some() {
        let why = "[lang] cannot be specified for stored scripts";
        return Err(IndexError::illegal_argument(why));
    }
    Ok(Some(Definition {
        text,
        lang: lang.unwrap_or_else(|| PAINLESS.to_owned()),
        options: None,
        params: params.unwrap_or_else(|| "{}".to_owned()),
    }))
}

#[derive(Default)]
struct Parts {
    text: Option<Text>,
    lang: Option<String>,
    options: Vec<(String, String)>,
    params: Option<String>,
}

/// Reads a script: its text alone, or an object with it. It is in painless unless it says otherwise.
///
/// # Errors
///
/// 400 for one that OpenSearch refuses, with the place in the request.
pub fn read(node: &Node) -> Read<Definition> {
    read_as(node, PAINLESS)
}

/// [`read`] with another language for a script that names none.
///
/// # Errors
///
/// 400 for one that OpenSearch refuses, with the place in the request.
pub fn read_as(node: &Node, lang: &str) -> Read<Definition> {
    if let Kind::String(source) = &node.kind {
        return Ok(Definition {
            text: Text::Inline(source.clone()),
            lang: lang.to_owned(),
            options: None,
            params: "{}".to_owned(),
        });
    }
    let (parts, ()) = SCRIPT.read(node, part, |_| Ok(()))?;
    parts
        .build(lang)
        .map_err(|why| at(node.end, IndexError::illegal_argument(why)))
}

fn part(parts: &mut Parts, field: &Field) -> Read<()> {
    let is_named = parts.text.is_some();
    match (field.name.as_str(), &field.value.kind) {
        ("source" | "inline" | "id" | "stored", Kind::String(_) | Kind::Object(_)) if is_named => {
            let why = "must only use one of [source, id] when specifying a script";
            let why = at(field.value.pos, IndexError::illegal_argument(why));
            return Err(SCRIPT.failed(field, why));
        }
        ("source" | "inline", Kind::String(_)) => {
            parts.text = Some(Text::Inline(field.value.as_text()));
        }
        ("source" | "inline", Kind::Object(_)) => {
            parts.text = Some(Text::Inline(field.value.to_text()));
            let json = "application/json; charset=UTF-8".to_owned();
            parts.options.push((CONTENT_TYPE.to_owned(), json));
        }
        ("id" | "stored", _) => parts.text = Some(Text::Stored(SCRIPT.text(field)?)),
        ("lang", _) => parts.lang = Some(SCRIPT.text(field)?),
        ("params", Kind::Object(_)) => parts.params = Some(field.value.to_text()),
        ("options", Kind::Object(options)) => {
            let options = options.iter();
            let options = options.map(|option| (option.name.clone(), option.value.as_text()));
            parts.options.extend(options);
        }
        ("source" | "inline" | "params" | "options", _) => return Err(SCRIPT.refused(field)),
        _ => return Err(SCRIPT.unknown(field)),
    }
    Ok(())
}

impl Parts {
    fn build(self, lang: &str) -> Result<Definition, String> {
        let Some(text) = self.text else {
            let why =
                "must specify either [source] for an inline script or [id] for a stored script";
            return Err(why.to_owned());
        };
        let shown = |options: &[&(String, String)]| {
            let options: Vec<String> = options
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect();
            format!("{{{}}}", options.join(", "))
        };
        if matches!(text, Text::Stored(_)) {
            if self.lang.is_some() {
                return Err("illegally specified <lang> for a stored script".to_owned());
            }
            if !self.options.is_empty() {
                let why = "field [options] cannot be specified using a stored script";
                return Err(why.to_owned());
            }
        }
        let options = self.options.iter();
        let unknown: Vec<_> = options.filter(|(name, _)| name != CONTENT_TYPE).collect();
        if !unknown.is_empty() {
            let shown = shown(&unknown);
            return Err(format!("illegal compiler options [{shown}] specified"));
        }
        let options = self.options.last().map(|option| shown(&[option]));
        Ok(Definition {
            text,
            lang: self.lang.unwrap_or_else(|| lang.to_owned()),
            options,
            params: self.params.unwrap_or_else(|| "{}".to_owned()),
        })
    }
}

impl Definition {
    /// Whether it is the id of a stored script.
    #[must_use]
    pub const fn is_stored(&self) -> bool {
        !matches!(self.text, Text::Inline(_))
    }

    /// Whether the script may give another value for the same document and the same request, so that no answer of it may be
    /// kept: it is stored under a name, or it reads the clock or chance.
    #[must_use]
    pub fn may_change(&self) -> bool {
        let changes = |source: &String| CHANGING.iter().any(|name| source.contains(name));
        match &self.text {
            Text::Inline(source) => changes(source),
            Text::Stored(_) | Text::Found(..) => true,
        }
    }

    /// The script as one for a template.
    pub(crate) fn template(&self) -> Template {
        match &self.text {
            Text::Inline(source) => Template::Inline(source.clone()),
            Text::Stored(id) | Text::Found(id, _) => Template::Stored(id.clone()),
        }
    }

    /// The language that the request gives it, which a stored script has of its own.
    #[must_use]
    pub fn lang(&self) -> &str {
        &self.lang
    }

    /// The JSON object of the values of the script.
    #[must_use]
    pub fn params(&self) -> &str {
        &self.params
    }

    /// Looks the script up among `scripts` if the request names it.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the scripts cannot be read. That there is no such script comes out once it has to run.
    pub fn find(&mut self, scripts: &Scripts) -> Result<(), IndexError> {
        let Text::Stored(id) = &self.text else {
            return Ok(());
        };
        if let Some(script) = scripts.get(id)? {
            self.text = Text::Found(id.clone(), script.source);
            self.lang = script.lang;
        }
        Ok(())
    }

    /// The text of the script, and what its errors call it.
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` for a stored script that was not found.
    pub fn text(&self) -> Result<(&str, &str), IndexError> {
        match &self.text {
            Text::Inline(source) => Ok((source, source)),
            Text::Found(id, source) => Ok((source, id)),
            Text::Stored(id) => {
                let why = format!("unable to find script [{id}] in cluster state");
                Err(IndexError::of(ErrorKind::ResourceNotFoundException, why))
            }
        }
    }

    /// [`Self::text`] of a script in painless.
    ///
    /// # Errors
    ///
    /// Those of [`Self::text`]; 400 for a language that has no scripts
    /// for `context`, and for options that painless does not have.
    pub fn source(&self, context: &str) -> Result<(&str, &str), IndexError> {
        let (source, name) = self.text()?;
        let why = match (self.lang.as_str(), &self.options) {
            (PAINLESS, None) => return Ok((source, name)),
            (PAINLESS, Some(options)) => {
                format!("Unrecognized compile-time parameter(s): {options}")
            }
            ("mustache", _) => {
                format!("mustache engine does not know how to handle context [{context}]")
            }
            ("expression", _) => {
                format!("expression engine does not know how to handle script context [{context}]")
            }
            (lang, _) => format!("script_lang not supported [{lang}]"),
        };
        Err(IndexError::illegal_argument(why))
    }

    /// The script as OpenSearch's explanations show it.
    #[must_use]
    pub(crate) fn shown(&self) -> String {
        let params = serde_json::from_str(&self.params).unwrap_or_default();
        let params = java_hash::shown(&params);
        let named = self.named();
        if self.is_stored() {
            return format!(
                "Script{{type=stored, lang='null', idOrCode='{named}', options=null, params={params}}}"
            );
        }
        let (lang, options) = (&self.lang, self.options.as_deref().unwrap_or("{}"));
        format!(
            "Script{{type=inline, lang='{lang}', idOrCode='{named}', options={options}, params={params}}}"
        )
    }

    /// The script as OpenSearch writes it into a definition.
    #[must_use]
    pub fn render(&self) -> Json {
        let params: Json = serde_json::from_str(&self.params).unwrap_or_default();
        let mut shown = match &self.text {
            Text::Inline(source) => json!({"source": source, "lang": self.lang}),
            Text::Stored(id) | Text::Found(id, _) => json!({"id": id}),
        };
        let kind = self.options.as_deref().and_then(|options| {
            let options = options.strip_prefix(&format!("{{{CONTENT_TYPE}="))?;
            options.strip_suffix('}')
        });
        if let Some(kind) = kind {
            let source = serde_json::from_str(self.named()).ok();
            if let Some(source) = source.filter(Json::is_object) {
                shown["source"] = source;
            }
            shown["options"] = json!({CONTENT_TYPE: kind});
        }
        if params.as_object().is_some_and(|params| !params.is_empty()) {
            shown["params"] = params;
        }
        shown
    }

    /// The script with the number `value` as its param `name`.
    #[must_use]
    pub fn with(&self, name: &str, value: usize) -> Self {
        let params = self.params.trim_end();
        let params = params.strip_suffix('}').unwrap_or(params);
        let is_first = params.trim_end().ends_with('{');
        let comma = if is_first { "" } else { "," };
        Self {
            // The last of several params with one name counts.
            params: format!("{params}{comma}\"{name}\":{value}}}"),
            ..self.clone()
        }
    }

    /// The script with `params` in place of its own.
    #[must_use]
    pub(crate) fn with_params(self, params: &serde_json::Map<String, serde_json::Value>) -> Self {
        Self {
            params: serde_json::to_string(params).unwrap_or_default(),
            ..self
        }
    }

    /// What errors call the script: its text, or the id of a stored one.
    #[must_use]
    pub fn named(&self) -> &str {
        match &self.text {
            Text::Inline(source) => source,
            Text::Found(id, _) | Text::Stored(id) => id,
        }
    }

    /// The script, ready to run for `context`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::source`] and [`compile`].
    pub fn ready(&self, context: For) -> Result<Arc<Script>, IndexError> {
        compile(context, self.source(context.name())?.0)
    }

    /// Runs `ready`, which is this script, on `ctx`.
    ///
    /// # Errors
    ///
    /// Those of [`run`](super::run).
    pub fn run(&self, ready: &Script, ctx: Value) -> Result<Value, IndexError> {
        run(ready, self.named(), vec![fixed(self.params())?, ctx])
    }
}
