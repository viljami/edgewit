//! `_scripts/painless/_execute`: runs a script and shows what it gives.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/exec-script/>

use edgewit_painless::value::show;

use super::{Definition, For, compile, fixed, read, run};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind},
    object_shape::{Read, Shape},
    search::request::first_value,
};

const REQUEST: Shape = Shape {
    name: "painless_execute_request",
    required: &["script"],
    optional: &["context", "context_setup"],
};
const SETUP: Shape = Shape {
    name: "execute_script_context",
    required: &[],
    optional: &["index", "document", "query"],
};

#[derive(Default)]
struct Parts {
    script: Option<Definition>,
    context: Option<String>,
}

/// What the script of the request `body` gives, as a text.
///
/// # Errors
///
/// 400 for a body that OpenSearch refuses, for a script that fails, and for one that needs an index: those of the contexts
/// `filter` and `score`.
pub fn execute(body: &str) -> Result<String, IndexError> {
    let node = first_value(body)?
        .ok_or_else(|| IndexError::parse("request body or source parameter is required"))?;
    let (parts, ()) = REQUEST
        .read(&node, part, |parts| known(parts.context.as_deref()))
        .map_err(|why| *why.error)?;
    let Some(script) = &parts.script else {
        return Err(IndexError::illegal_argument("Required [script]"));
    };
    if script.is_stored() {
        return Err(IndexError::validation("only inline scripts are supported"));
    }
    let (source, name) = script.source(For::Test.name())?;
    let ready = compile(For::Test, source)?;
    let result = run(&ready, name, vec![fixed(script.params())?])?;
    Ok(show(&result))
}

fn known(context: Option<&str>) -> Result<(), IndexError> {
    match context {
        None | Some("painless_test") => Ok(()),
        Some(context @ ("filter" | "score")) => Err(IndexError::illegal_argument(format!(
            "Edgewit runs no scripts for the context [{context}]"
        ))),
        Some(context) => Err(IndexError::of(
            ErrorKind::UnsupportedOperationException,
            format!("unsupported script context name [{context}]"),
        )),
    }
}

fn part(parts: &mut Parts, field: &Field) -> Read<()> {
    match (field.name.as_str(), &field.value.kind) {
        ("script", Kind::Object(_)) => {
            let script = read(&field.value).map_err(|why| REQUEST.failed(field, why))?;
            parts.script = Some(script);
        }
        ("context", _) => parts.context = Some(REQUEST.text(field)?),
        ("context_setup", Kind::Object(_)) => {
            let read = |(): &mut (), field: &Field| match field.name.as_str() {
                "index" => SETUP.text(field).map(|_| ()),
                "document" | "query" => SETUP.object(field).map(|_| ()),
                _ => Err(SETUP.unknown(field)),
            };
            let setup = SETUP.read(&field.value, read, |()| Ok(()));
            setup.map_err(|why| REQUEST.failed(field, why))?;
        }
        ("script" | "context_setup", _) => return Err(REQUEST.refused(field)),
        _ => return Err(REQUEST.unknown(field)),
    }
    Ok(())
}
