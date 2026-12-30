//! `_scripts/painless/_execute`: tries a script, on its own or on a document that is written nowhere.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/exec-script/>

use edgewit_painless::value::show;

use super::{Definition, For, compile, fixed, read, run};
use crate::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind},
    object_shape::{Read, Shape, at},
    search::{
        query::{self, Query},
        request::first_value,
        sample::{self, Sample},
    },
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
    setup: Option<Setup>,
}

#[derive(Default)]
struct Setup {
    index: Option<String>,
    document: Option<String>,
    query: Option<Query>,
}

/// A script to try.
pub enum Trial {
    Alone(Definition),
    /// One that reads a document as if the index `index` had it.
    On {
        index: String,
        script: Box<(Definition, For)>,
        sample: Box<Sample>,
    },
}

/// Reads the request `body`.
///
/// # Errors
///
/// 400 for a body that OpenSearch refuses.
pub fn trial(body: &str) -> Result<Trial, IndexError> {
    let node = first_value(body)?
        .ok_or_else(|| IndexError::parse("request body or source parameter is required"))?;
    let (parts, context) = REQUEST
        .read(&node, part, |parts| known(parts.context.as_deref()))
        .map_err(|why| *why.error)?;
    let Some(script) = parts.script else {
        return Err(IndexError::illegal_argument("Required [script]"));
    };
    let Setup {
        index,
        document,
        query,
    } = parts.setup.unwrap_or_default();
    let mut wrong: Vec<String> = Vec::new();
    if script.is_stored() {
        wrong.push("only inline scripts are supported".to_owned());
    }
    if context != For::Test {
        if index.is_none() {
            wrong.push("index is a required parameter for current context".to_owned());
        }
        if document.is_none() {
            wrong.push("document is a required parameter for current context".to_owned());
        }
    }
    if !wrong.is_empty() {
        return Err(IndexError::validations(&wrong));
    }
    Ok(match (context, index, document) {
        (For::Filter | For::Score, Some(index), Some(document)) => Trial::On {
            index,
            script: Box::new((script, context)),
            sample: Box::new(Sample { document, query }),
        },
        _ => Trial::Alone(script),
    })
}

/// What a script on its own gives, as a text.
///
/// # Errors
///
/// 400 for a script that fails.
pub fn alone(script: &Definition) -> Result<String, IndexError> {
    let (source, name) = script.source(For::Test.name())?;
    let ready = compile(For::Test, source)?;
    let result = run(&ready, name, vec![fixed(script.params())?])?;
    Ok(show(&result))
}

/// What a script gives for the document of `sample` in the index of `meta`: `true` or `false` for a filter, and a number for
/// a score.
///
/// # Errors
///
/// 400 for a script that fails, and for a document that the index does not take.
pub fn on(
    meta: &IndexMeta,
    (script, context): &(Definition, For),
    sample: &Sample,
) -> Result<serde_json::Value, IndexError> {
    super::left(&sample::run(meta, sample, (script, *context))?)
}

fn known(context: Option<&str>) -> Result<For, IndexError> {
    match context {
        None | Some("painless_test") => Ok(For::Test),
        Some("filter") => Ok(For::Filter),
        Some("score") => Ok(For::Score),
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
            let setup = SETUP.read(&field.value, setup, |_| Ok(()));
            let (setup, ()) = setup.map_err(|why| REQUEST.failed(field, why))?;
            parts.setup = Some(setup);
        }
        ("script" | "context_setup", _) => return Err(REQUEST.refused(field)),
        _ => return Err(REQUEST.unknown(field)),
    }
    // OpenSearch looks at the context once it has all three.
    if parts.script.is_some()
        && parts.setup.is_some()
        && let Some(context) = &parts.context
        && let Err(why) = known(Some(context))
    {
        let what = format!(
            "Failed to build [{}] after last required field arrived",
            REQUEST.name
        );
        let end = field.value.end;
        let built = IndexError::of(ErrorKind::XContentParseException, what).with_caused_by(why);
        return Err(REQUEST.failed(field, at(end, built)));
    }
    Ok(())
}

fn setup(setup: &mut Setup, field: &Field) -> Read<()> {
    match (field.name.as_str(), &field.value.kind) {
        ("index", _) => setup.index = Some(SETUP.text(field)?),
        ("document", Kind::Object(_)) => setup.document = Some(field.value.to_text()),
        ("query", Kind::Object(_)) => {
            let query = query::parse(&field.value).map_err(|why| at(field.value.pos, why));
            setup.query = Some(query.map_err(|why| SETUP.failed(field, why))?);
        }
        ("document" | "query", _) => return Err(SETUP.refused(field)),
        _ => return Err(SETUP.unknown(field)),
    }
    Ok(())
}
