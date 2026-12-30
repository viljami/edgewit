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
    classes::{Done, scores::EXPLANATION},
    fault::{Fault, thrown},
    run::Limits,
    types::{Num, Type},
    value::{MapKind, Value},
};

pub use edgewit_painless::classes::{Library, Member, Shown, functions, shown as classes};

use crate::{error::IndexError, scripts::check_size, stop};

mod by_query;
mod ctx;
mod definition;
mod execute;
mod failed;
mod help;
mod json;
mod times;

pub use by_query::{Changed, Hit, Moved, change};
pub use ctx::{Ctx, nothing};
pub(crate) use definition::read_as;
pub use definition::{Definition, read, read_loosely};
pub use execute::{Trial, alone, on as on_sample, trial};
pub(crate) use help::fault as fault_of;
pub use json::{given, left, node, object_of};
pub(crate) use json::{object, value_of};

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
    /// The `script` query: whether a document is a match.
    Filter,
    /// The score of a document.
    Score,
    /// A field of `script_fields`.
    Field,
    /// What a sort by `_script` puts a document at, as a number or as a text.
    NumberSort,
    StringSort,
    /// How many of its terms a `terms_set` query asks for.
    TermsSet,
}

impl For {
    /// Every context that scripts run in.
    pub const ALL: [Self; 10] = [
        Self::Field,
        Self::Filter,
        Self::Ingest,
        Self::NumberSort,
        Self::Test,
        Self::Condition,
        Self::Score,
        Self::StringSort,
        Self::TermsSet,
        Self::Update,
    ];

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
            Self::Filter => "filter",
            Self::Score => "score",
            Self::Field => "field",
            Self::NumberSort => "number_sort",
            Self::StringSort => "string_sort",
            Self::TermsSet => "terms_set",
        }
    }

    /// What a script gives for a document that it must not see: no match, no score.
    pub(crate) const fn nothing(self) -> Value {
        match self {
            Self::Filter => Value::Bool(false),
            Self::Score => Value::Double(0.0),
            _ => Value::Null,
        }
    }

    /// Whose classes and methods its scripts have besides those of every script.
    #[must_use]
    pub fn library(self) -> Library {
        matches!(self, Self::Ingest | Self::Score).then(|| self.name())
    }

    fn context(self) -> Context {
        let double = || Type::Num(Num::Double);
        let map = |name| (name, Type::class("Map"));
        let mut variables = vec![map("params")];
        let gives = match self {
            Self::Test | Self::Field => Type::Def,
            Self::Update | Self::Ingest => Type::Void,
            Self::Condition | Self::Filter => Type::Bool,
            Self::Score | Self::NumberSort => double(),
            Self::StringSort => Type::class("String"),
            Self::TermsSet => Type::class("Number"),
        };
        match self {
            Self::Test => {}
            Self::Update | Self::Ingest | Self::Condition => variables.push(map("ctx")),
            _ => variables.push(map("doc")),
        }
        if matches!(self, Self::Score | Self::NumberSort | Self::StringSort) {
            variables.push(("_score", double()));
        }
        if self == Self::Score {
            variables.push(("explanation", Type::class(EXPLANATION)));
        }
        Context {
            variables,
            gives,
            library: self.library(),
            arguments: usize::from(matches!(self, Self::Condition | Self::Score)),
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
    run_with(script, name, given, &help::done)
}

/// [`run`] where `help` does what only scripts of one context can do.
pub(crate) fn run_with(
    script: &Script,
    name: &str,
    given: Vec<Value>,
    help: &dyn Fn(&str, &[Value]) -> Done,
) -> Result<Value, IndexError> {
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
        help: &|name, of| match name.strip_prefix("time.") {
            Some(name) => times::done(name, of),
            None => help(name, of),
        },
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
