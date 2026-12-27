//! The templates of `_rank_eval`, each a script in mustache.

use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    mustache::Template,
    object_shape::{Read, Shape, at},
    scripts::{MUSTACHE, Scripts},
    search_template::Script,
};

const NAMED: Shape = Shape {
    name: "script_with_id",
    required: &["id", "template"],
    optional: &[],
};
const SCRIPT: Shape = Shape {
    name: "script",
    required: &[],
    optional: &[],
};

/// A template as its request gives it.
#[derive(Debug, Clone, Default)]
pub struct Source {
    script: Option<Script>,
    lang: Option<String>,
}

impl Source {
    /// The template, ready for values.
    ///
    /// # Errors
    ///
    /// 400 for a template OpenSearch refuses, 404 for a stored script that there is not.
    pub fn template(&self, scripts: &Scripts) -> Result<Template, IndexError> {
        if let Some(lang) = self.lang.as_deref().filter(|lang| *lang != MUSTACHE) {
            return Err(IndexError::illegal_argument(format!(
                "script_lang not supported [{lang}]"
            )));
        }
        let script = self.script.as_ref();
        script.ok_or_else(nothing)?.template(scripts)
    }
}

/// Reads a template with its name.
pub fn parse(node: &Node) -> Read<(String, Source)> {
    let read = |(id, source): &mut (String, Source), field: &Field| {
        match (field.name.as_str(), &field.value.kind) {
            ("id", _) => *id = NAMED.text(field)?,
            ("template", Kind::Object(_)) => {
                *source = script(&field.value).map_err(|why| NAMED.failed(field, why))?;
            }
            ("template", _) => return Err(NAMED.refused(field)),
            _ => return Err(NAMED.unknown(field)),
        }
        Ok(())
    };
    NAMED.read(node, read, |_| Ok(())).map(|(parts, ())| parts)
}

fn script(node: &Node) -> Read<Source> {
    let read = |source: &mut Source, field: &Field| {
        let is_named = source.script.is_some();
        match (field.name.as_str(), &field.value.kind) {
            ("source" | "id", Kind::String(_) | Kind::Object(_)) if is_named => {
                let why = "must only use one of [source, id] when specifying a script";
                let why = at(field.value.pos, IndexError::illegal_argument(why));
                return Err(SCRIPT.failed(field, why));
            }
            ("source", Kind::String(_) | Kind::Object(_)) => {
                source.script = Some(Script::Inline(field.value.as_text()));
            }
            ("id", _) => source.script = Some(Script::Stored(SCRIPT.text(field)?)),
            ("lang", _) => source.lang = Some(SCRIPT.text(field)?),
            // Each request has its own values, and a template that a request writes is always JSON.
            ("params" | "options", Kind::Object(_)) => {}
            ("source" | "params" | "options", _) => return Err(SCRIPT.refused(field)),
            _ => return Err(SCRIPT.unknown(field)),
        }
        Ok(())
    };
    let (source, ()) = SCRIPT.read(node, read, |_| Ok(()))?;
    match (&source.script, &source.lang) {
        (None, _) => Err(at(node.end, nothing())),
        (Some(Script::Stored(_)), Some(_)) => {
            let why = "illegally specified <lang> for a stored script";
            Err(at(node.end, IndexError::illegal_argument(why)))
        }
        _ => Ok(source),
    }
}

fn nothing() -> IndexError {
    IndexError::illegal_argument(
        "must specify either [source] for an inline script or [id] for a stored script",
    )
}
