//! Scripts in pipelines (ADR 0487): the `script` processor, and the `if` of every processor.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/script/>

use std::sync::Arc;

use edgewit_painless::{
    Script,
    fault::HOLDS_ITSELF,
    value::{MapKind, Value as Held},
};
use serde_json::Value;

use super::{Env, Flow, Step};
use crate::{
    error::{ErrorKind, IndexError},
    ingest::{Stores, config::Config, document::Document, java},
    painless::{self, Definition, For},
    scripts::Scripts,
};

/// A script of a pipeline.
#[derive(Debug)]
pub(crate) struct Runs {
    definition: Definition,
    context: For,
    /// Ready to run; a stored one is looked up for each document instead, since another may be stored meanwhile.
    ready: Option<Arc<Script>>,
    scripts: Option<Arc<Scripts>>,
}

impl Runs {
    /// The script that `given` defines, for a processor with `config`.
    ///
    /// # Errors
    ///
    /// 400 for a script that cannot be read, and 404 for a stored one that is not there.
    fn read(
        given: &Value,
        context: For,
        config: &Config,
        scripts: Option<&Arc<Scripts>>,
    ) -> Result<Self, IndexError> {
        let node = painless::node(&given.to_string())?;
        let definition =
            painless::read(&node).map_err(|stopped| config.unexpected(*stopped.error))?;
        Self::made(definition, context, scripts, |found, error| {
            match error.kind {
                ErrorKind::IllegalArgumentException if found.lang != "mustache" => {
                    config.unexpected(error)
                }
                ErrorKind::IllegalArgumentException => error,
                _ => config.wrap(error),
            }
        })
    }

    /// The script of `definition`. `refused` makes the error for one that cannot be read.
    ///
    /// # Errors
    ///
    /// 400 for a script that cannot be read, and 404 for a stored one that is not there.
    pub(crate) fn made(
        definition: Definition,
        context: For,
        scripts: Option<&Arc<Scripts>>,
        refused: impl FnOnce(&Definition, IndexError) -> IndexError,
    ) -> Result<Self, IndexError> {
        let mut runs = Self {
            definition,
            context,
            ready: None,
            scripts: scripts.cloned(),
        };
        let found = runs.found()?;
        let ready = found
            .ready(context)
            .map_err(|error| refused(&found, error))?;
        if !runs.definition.is_stored() {
            runs.ready = Some(ready);
        }
        Ok(runs)
    }

    /// The script, looked up if it is a stored one.
    fn found(&self) -> Result<Definition, IndexError> {
        let mut definition = self.definition.clone();
        if let Some(scripts) = &self.scripts {
            definition.find(scripts)?;
        }
        Ok(definition)
    }

    /// Runs the script, which changes `ctx`.
    ///
    /// # Errors
    ///
    /// Those of the script, and 404 for a stored one that is gone.
    pub(crate) fn run(&self, ctx: Held) -> Result<Held, IndexError> {
        if let Some(ready) = &self.ready {
            return self.definition.run(ready, ctx);
        }
        let found = self.found()?;
        found.run(&*found.ready(self.context)?, ctx)
    }
}

/// The `if` of a processor.
#[derive(Debug)]
pub struct Condition(Runs);

impl Condition {
    /// Reads the `if` of the processor with `config`: a script, or the text of one.
    ///
    /// # Errors
    ///
    /// 400 for a script that cannot be read, 404 for a stored one that is not there, and OpenSearch's `parse_exception` for
    /// anything else.
    pub(super) fn read(
        given: &Value,
        config: &Config,
        stores: &Stores,
    ) -> Result<Self, IndexError> {
        if !matches!(given, Value::String(_) | Value::Object(_)) {
            let given = java::type_name(given);
            let why = format!("[script] property isn't a map or string, but of type [{given}]");
            let error = IndexError::parse(why).with_metadata("processor_type", "conditional");
            return Err(error.with_metadata("property_name", "script"));
        }
        Runs::read(given, For::Condition, config, stores.scripts.get()).map(Self)
    }

    /// Whether the processor runs on `doc`.
    ///
    /// # Errors
    ///
    /// Those of the script.
    pub(super) fn holds(&self, doc: &Document) -> Result<bool, IndexError> {
        let ctx = painless::object_of(doc.ctx(), MapKind::Shown);
        Ok(matches!(self.0.run(ctx)?, Held::Bool(true)))
    }

    /// The text of its script, or the id of a stored one.
    pub(super) fn shown(&self) -> &str {
        self.0.definition.named()
    }
}

#[derive(Debug)]
struct Scripted(Runs);

/// Parses `script`: a script, whose options stand among those of the processor.
///
/// # Errors
///
/// 400 for a script that cannot be read, and 404 for a stored one that is not there.
pub(super) fn parse(config: &mut Config, stores: &Stores) -> Result<Box<dyn Step>, IndexError> {
    let given = Value::Object(config.rest());
    let runs = Runs::read(&given, For::Ingest, config, stores.scripts.get())?;
    Ok(Box::new(Scripted(runs)))
}

impl Step for Scripted {
    fn run(&self, doc: &mut Document, _: &mut Env<'_>) -> Result<Flow, IndexError> {
        let ctx = painless::object_of(doc.ctx(), MapKind::Hash);
        self.0.run(ctx.clone()).map_err(|mut error| {
            if error.reason == HOLDS_ITSELF {
                error.reason.push_str(" (ingest script)");
            }
            error
        })?;
        if let Value::Object(left) = painless::left(&ctx)? {
            *doc.ctx_mut() = left;
        }
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests;
