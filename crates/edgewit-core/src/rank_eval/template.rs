//! The templates of `_rank_eval`, each a script in mustache.

use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    mustache::Template,
    object_shape::{Read, Shape},
    painless::{Definition, read_as},
    scripts::{MUSTACHE, Scripts},
};

const NAMED: Shape = Shape {
    name: "script_with_id",
    required: &["id", "template"],
    optional: &[],
};

/// A template as its request gives it.
#[derive(Debug, Clone, Default)]
pub struct Source(Option<Definition>);

impl Source {
    /// The template, ready for values.
    ///
    /// # Errors
    ///
    /// 400 for a template OpenSearch refuses, 404 for a stored script that there is not.
    pub fn template(&self, scripts: &Scripts) -> Result<Template, IndexError> {
        let Some(script) = &self.0 else {
            let why =
                "must specify either [source] for an inline script or [id] for a stored script";
            return Err(IndexError::illegal_argument(why));
        };
        if script.lang != MUSTACHE {
            let why = format!("script_lang not supported [{}]", script.lang);
            return Err(IndexError::illegal_argument(why));
        }
        script.template().template(scripts)
    }
}

/// Reads a template with its name.
pub fn parse(node: &Node) -> Read<(String, Source)> {
    let read = |(id, source): &mut (String, Source), field: &Field| {
        match (field.name.as_str(), &field.value.kind) {
            ("id", _) => *id = NAMED.text(field)?,
            ("template", Kind::Object(_)) => {
                let script = read_as(&field.value, MUSTACHE);
                source.0 = Some(script.map_err(|why| NAMED.failed(field, why))?);
            }
            ("template", _) => return Err(NAMED.refused(field)),
            _ => return Err(NAMED.unknown(field)),
        }
        Ok(())
    };
    NAMED.read(node, read, |_| Ok(())).map(|(parts, ())| parts)
}
