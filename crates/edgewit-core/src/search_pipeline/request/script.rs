//! The `script` processor (ADR 0496): a script changes how much a search shows, and what is kept for the processors after it.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/script-processor/>

mod context;
mod source;

use std::{cell::RefCell, rc::Rc, sync::Arc};

use edgewit_painless::{
    classes::Done,
    fault::thrown,
    map::{Kept, Map as Held},
    value::{Lookup, MapKind, Object, Value, compare},
};
use serde_json::{Map, Value as Json};

use self::{context::Context, source::Source};
use super::{State, Step};
use crate::{
    error::{ErrorKind, IndexError},
    ingest::{config::Config, processor::script::Runs},
    painless::{self, Carried, For},
    scripts::Scripts,
};

#[derive(Debug)]
struct Scripted(Runs);

/// The options of the processor that are those of its script.
const OPTIONS: [&str; 6] = ["id", "source", "inline", "lang", "params", "options"];

/// Parses `script`: a script, whose options stand among those of the processor.
pub(super) fn parse(
    config: &mut Config,
    scripts: Option<&Arc<Scripts>>,
) -> Result<Box<dyn Step>, IndexError> {
    let given = OPTIONS.into_iter();
    let given = given.filter_map(|name| Some((name.to_owned(), config.take(name)?)));
    let node = painless::node(&Json::Object(given.collect()).to_string())?;
    let definition = painless::read(&node).map_err(|stopped| *stopped.error)?;
    let runs = Runs::made(definition, For::Search, scripts, |_, error| {
        match error.kind {
            ErrorKind::ScriptException => config.wrap(error),
            _ => error,
        }
    })?;
    Ok(Box::new(Scripted(runs)))
}

impl Step for Scripted {
    fn run(&self, body: &mut Map<String, Json>, state: &mut State) -> Result<(), IndexError> {
        let search = Rc::new(RefCell::new(std::mem::take(body)));
        let kept = std::mem::take(&mut state.kept).into_iter();
        let kept = kept.map(|(name, value)| (name, value.into_value()));
        let kept = Rc::new(RefCell::new(kept.collect()));
        let ran = self
            .0
            .run(ctx(Source(Rc::clone(&search)), Context(Rc::clone(&kept))));
        // What a script did before it failed stays, as in OpenSearch.
        *body = search.take();
        for (name, value) in kept.take() {
            let refuse = |class: &str| {
                format!("Edgewit cannot keep a [{class}] in the request_context, under [{name}]")
            };
            let value = Carried::of(&value, &refuse)?;
            state.kept.insert(name, value);
        }
        ran.map(|_| ())
    }
}

/// `ctx`, of which a script can change the two parts but not itself.
fn ctx(source: Source, context: Context) -> Value {
    let mut map = Held::new(Kept::Hashed);
    for (name, value) in [
        ("_source", lookup(source)),
        ("request_context", lookup(context)),
    ] {
        // Texts can always be compared.
        let _ = map.put(Value::text(name), value, &mut compare);
    }
    Value::map(MapKind::Fixed, map)
}

fn lookup(of: impl Lookup + 'static) -> Value {
    Value::object(Object::Lookup(Box::new(of)))
}

/// The error of every `method` of a map but those that read or write one value.
fn refused(method: &str) -> Option<Done> {
    let method = match method {
        "get" | "put" | "containsKey" | "getByPath" | "equals" | "hashCode" | "toString" => {
            return None;
        }
        "clear" | "compute" | "computeIfAbsent" | "computeIfPresent" | "containsValue"
        | "forEach" | "getOrDefault" | "isEmpty" | "keySet" | "merge" | "putAll"
        | "putIfAbsent" | "remove" | "replace" | "replaceAll" | "size" | "values" => method,
        "each" => "forEach",
        // What else Painless adds to maps goes over the entries.
        _ => "entrySet",
    };
    let why = format!("{method} Method not supported in Search pipeline script");
    Some(Err(thrown("UnsupportedOperationException", why)))
}

#[cfg(test)]
mod tests;
