//! A script that is part of a definition, such as that of an index, and is ready to run.

use std::{fmt, sync::Arc, time::Instant};

use edgewit_painless::{Script, value::Value};

use super::{Definition, For, LONGEST, cancelled, failed, help, run_from};
use crate::{
    error::{ErrorKind, IndexError},
    stop,
};

#[derive(Clone)]
pub(crate) struct Compiled {
    definition: Definition,
    script: Arc<Script>,
}

impl Compiled {
    /// `definition`, which holds its own text, as a script for `context`.
    ///
    /// # Errors
    ///
    /// Those of [`Definition::ready`].
    pub(crate) fn new(definition: Definition, context: For) -> Result<Self, IndexError> {
        let script = definition.ready(context)?;
        Ok(Self { definition, script })
    }

    /// Runs the script with the values of its variables. It may take the time that one run may, counted from `started`.
    ///
    /// # Errors
    ///
    /// Those of [`run`](super::run), and the cancelling of the search that it is for.
    pub(crate) fn run(&self, given: Vec<Value>, started: Instant) -> Result<Value, IndexError> {
        let name = self.definition.named();
        let (value, _) = run_from(&self.script, name, given, &help::done, started)?;
        if started.elapsed() > LONGEST {
            let why = failed::thrown(cancelled(too_long()));
            return Err(
                IndexError::of(ErrorKind::ScriptException, "runtime error").with_caused_by(why)
            );
        }
        stop::check()?;
        Ok(value)
    }

    pub(crate) fn shown(&self) -> String {
        self.definition.shown()
    }
}

pub(super) fn too_long() -> String {
    let seconds = LONGEST.as_secs();
    format!("the script ran for more than {seconds}s")
}

impl fmt::Debug for Compiled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.shown())
    }
}

/// A script is what its text says.
impl PartialEq for Compiled {
    fn eq(&self, other: &Self) -> bool {
        self.definition == other.definition
    }
}

impl Eq for Compiled {}
