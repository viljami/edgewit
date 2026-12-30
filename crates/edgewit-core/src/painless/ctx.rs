//! `ctx`: a document with what is known of it, which a script changes.

use edgewit_painless::{
    map::{Kept, Map},
    value::{MapKind, Object, Value, compare, entries, show},
};
use serde_json::{Map as Fields, Value as Json};

use super::{Definition, For, compile, failed, fixed, given, left, run};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::Node,
};

/// The `ctx` of a script.
pub struct Ctx(Value);

/// The class of a text, as Java's messages have it.
const TEXT: &str = "java.lang.String";

impl Ctx {
    /// The `ctx` of the document `source`, with `op` as what becomes of it, and what else is `known`.
    #[must_use]
    pub fn new(op: &str, source: &Node, known: Vec<(&'static str, Value)>) -> Self {
        let mut map = Map::new(Kept::Hashed);
        let own = [("op", Value::text(op)), ("_source", given(source))];
        for (name, value) in known.into_iter().chain(own) {
            // Texts can always be compared.
            let _ = map.put(Value::text(name), value, &mut compare);
        }
        Self(Value::map(MapKind::Hash, map))
    }

    /// Runs `script` on this `ctx`.
    ///
    /// # Errors
    ///
    /// Those of [`Definition::source`], [`compile`] and [`run`].
    pub fn run(&self, script: &Definition) -> Result<(), IndexError> {
        let (source, name) = script.source(For::Update.name())?;
        let ready = compile(For::Update, source)?;
        run(&ready, name, vec![fixed(script.params())?, self.0.clone()]).map(|_| ())
    }

    /// What the script left under `name`; nothing if it took it away.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<Value> {
        let Value::Object(object) = &self.0 else {
            return None;
        };
        let Object::Map(_, map) = &**object else {
            return None;
        };
        let kept = map.borrow().get(&Value::text(name), &mut compare);
        kept.ok().flatten()
    }

    /// Every name that the script left.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        let names = entries(&self.0);
        let names = names.iter().filter_map(|entry| {
            let Value::Object(entry) = entry else {
                return None;
            };
            let Object::Entry(name, ..) = &**entry else {
                return None;
            };
            Some(show(name))
        });
        names.collect()
    }

    /// What has to become of the document.
    ///
    /// # Errors
    ///
    /// 500 for an `op` that is not a text, as in OpenSearch.
    pub fn op(&self) -> Result<String, IndexError> {
        match self.get("op") {
            Some(Value::Text(op)) => Ok(op.to_string()),
            None | Some(Value::Null) => Err(IndexError::of(
                ErrorKind::NullPointerException,
                "Cannot invoke \"String.hashCode()\" because \"<local3>\" is null",
            )),
            Some(other) => Err(failed::wrong_class(&other, TEXT)),
        }
    }

    /// The document as the script left it; nothing if it took it away.
    ///
    /// # Errors
    ///
    /// 500 for a `_source` that is not an object, and the errors of [`left`].
    pub fn source(&self) -> Result<Option<Fields<String, Json>>, IndexError> {
        let source = self.get("_source").unwrap_or(Value::Null);
        match left(&source)? {
            Json::Object(document) => Ok(Some(document)),
            Json::Null => Ok(None),
            _ => Err(failed::wrong_class(&source, "java.util.Map")),
        }
    }
}

/// The error for a script that takes the document away.
#[must_use]
pub fn nothing() -> IndexError {
    let why = "Compressor detection can only be called on some xcontent bytes or compressed xcontent bytes";
    IndexError::mapper_parsing("failed to parse")
        .with_caused_by(IndexError::of(ErrorKind::NotXContentException, why))
}
