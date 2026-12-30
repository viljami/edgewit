//! Painless scripts (ADR 0486): how a request defines one, what it gets, and what comes of it. The language itself is
//! `edgewit-painless`.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use edgewit_painless::{
    Script,
    check::Context,
    fault::{Fault, thrown},
    run::Limits,
    types::Type,
    value::{MapKind, Value},
};

pub use edgewit_painless::classes::{Library, Member, Shown, shown as classes};

use crate::{error::IndexError, scripts::check_size, stop};

mod by_query;
mod ctx;
mod definition;
mod execute;
mod failed;
mod help;
mod json;

pub use by_query::{Changed, Hit, Moved, change};
pub use ctx::{Ctx, nothing};
pub(crate) use definition::read_as;
pub use definition::{Definition, read, read_loosely};
pub use execute::execute;
pub use json::{given, left, node, object_of};

/// The language, as requests name it.
pub const PAINLESS: &str = "painless";

/// How many bytes the values of a script may take over its whole run.
const BYTES: usize = 64 << 20;

/// How long a script may run: an update holds up the other writes of its shard.
const LONGEST: Duration = Duration::from_secs(10);

/// How many scripts are kept ready, as many as OpenSearch keeps.
const KEPT: usize = 100;

/// What a script is for, which decides what it gets and gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum For {
    /// `_scripts/painless/_execute`.
    Test,
    /// Changes `ctx`, a document with what is known of it.
    Update,
    /// The `script` processor of an ingest pipeline, which changes `ctx`, the document.
    Ingest,
    /// The `if` of a processor.
    Condition,
}

impl For {
    /// Every context that scripts run in.
    pub const ALL: [Self; 4] = [Self::Ingest, Self::Test, Self::Condition, Self::Update];

    /// The context `name`, if scripts run in it.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|context| context.name() == name)
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Test => "painless_test",
            Self::Update => "update",
            Self::Ingest => "ingest",
            Self::Condition => "processor_conditional",
        }
    }

    /// Whose classes and methods its scripts have besides those of every script.
    #[must_use]
    pub fn library(self) -> Library {
        (self == Self::Ingest).then(|| self.name())
    }

    fn context(self) -> Context {
        let map = |name| (name, Type::class("Map"));
        match self {
            Self::Test => Context {
                variables: vec![map("params")],
                gives: Type::Def,
                library: self.library(),
                arguments: usize::from(self == Self::Condition),
            },
            Self::Update | Self::Ingest => Context {
                variables: vec![map("params"), map("ctx")],
                gives: Type::Void,
                library: self.library(),
                arguments: usize::from(self == Self::Condition),
            },
            Self::Condition => Context {
                variables: vec![map("params"), map("ctx")],
                gives: Type::Bool,
                library: self.library(),
                arguments: usize::from(self == Self::Condition),
            },
        }
    }
}

type Ready = HashMap<(For, String), (Instant, Arc<Script>)>;

/// The scripts that ran last, by their texts.
static READY: LazyLock<Mutex<Ready>> = LazyLock::new(Mutex::default);

/// `source`, ready to run as a script for `context`.
///
/// # Errors
///
/// 400 `script_exception` for a script that cannot be read, `illegal_argument_exception` for one that is too long.
pub fn compile(context: For, source: &str) -> Result<Arc<Script>, IndexError> {
    let key = (context, source.to_owned());
    if let Some((used, script)) = ready().get_mut(&key) {
        *used = Instant::now();
        return Ok(Arc::clone(script));
    }
    check_size("inline", source.len(), source)?;
    let script = Script::new(source, &context.context());
    let script = Arc::new(script.map_err(|report| failed::script(*report, source))?);
    let mut ready = ready();
    if ready.len() >= KEPT {
        let oldest = ready.iter().min_by_key(|(_, (used, _))| *used);
        if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
            ready.remove(&oldest);
        }
    }
    ready.insert(key, (Instant::now(), Arc::clone(&script)));
    Ok(script)
}

fn ready() -> std::sync::MutexGuard<'static, Ready> {
    READY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `script`, whose errors call it `name`, with the values of its variables.
///
/// # Errors
///
/// 400 `script_exception` for what it throws and for a limit that it reaches.
pub fn run(script: &Script, name: &str, given: Vec<Value>) -> Result<Value, IndexError> {
    let started = Instant::now();
    let stop = || {
        if started.elapsed() > LONGEST {
            let seconds = LONGEST.as_secs();
            return Err(cancelled(format!(
                "the script ran for more than {seconds}s"
            )));
        }
        stop::check().map_err(|error| cancelled(error.reason))
    };
    let limits = Limits {
        bytes: BYTES,
        stop: &stop,
        help: help::done,
    };
    let result = script.run(given, &limits);
    result.map_err(|report| failed::script(*report, name))
}

fn cancelled(why: String) -> Fault {
    thrown("TaskCancelledException", why)
}

/// The `params` of a script, which it cannot change.
fn fixed(params: &str) -> Result<Value, IndexError> {
    let params = node(params)?;
    let fields = params.fields().unwrap_or_default();
    Ok(json::object(fields, MapKind::Fixed))
}

#[cfg(test)]
mod tests;
