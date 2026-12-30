//! Painless scripts (ADR 0486): how a request defines one, what it gets, and what comes of it. The language itself is
//! `edgewit-painless`.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>

use std::{
    cell::Cell,
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use edgewit_painless::{
    Script,
    check::Context,
    classes::{Done, facts, scores::EXPLANATION, watched::CTX},
    fault::{Fault, thrown},
    run::Limits,
    types::{Num, Type},
    value::{MapKind, Value},
};

pub use edgewit_painless::classes::{Library, Member, Shown, functions, shown as classes};

use crate::{error::IndexError, scripts::check_size, stop};

mod by_query;
mod carried;
mod compiled;
pub mod counts;
mod ctx;
mod definition;
mod execute;
mod expression;
mod failed;
mod help;
mod json;
mod settings;
mod times;
pub mod watched;

pub use by_query::{Changed, Hit, Moved, change};
pub use carried::Carried;
pub(crate) use compiled::Compiled;
pub use ctx::{Ctx, nothing};
pub use definition::{Definition, read, read_as, read_loosely};
pub use execute::{Trial, alone, on as on_sample, trial};
pub use expression::{CONTEXTS as EXPRESSIONS, EXPRESSION, expression};
pub(crate) use expression::{Made, failed as failed_expression};
pub(crate) use failed::wrong_class;
pub(crate) use help::fault as fault_of;
pub use json::{given, left, node, object_of};
pub(crate) use json::{object, value_of};
pub(crate) use settings::of_settings;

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
    /// The values that an aggregation takes of a document.
    Values,
    /// The parts of a `scripted_metric`: they start the state of a bucket on a shard, add a document to it, make a result of
    /// it, and make one of all shards'.
    Init,
    Map,
    Combine,
    Reduce,
    /// The scripts that see numbers of buckets: a number more in each, whether to keep it, what to make of a window of them, and
    /// how much a bucket stands out.
    BucketScript,
    BucketSelector,
    MovingFunction,
    Heuristic,
    /// How much a word of a text weighs, and the part of it that is the same for all texts.
    Similarity,
    SimilarityWeight,
    /// Whether a token filter takes a word.
    Token,
    /// Whether an `intervals` query takes a place.
    Interval,
    /// Changes a search before it runs.
    Search,
    /// The condition of an alerting trigger.
    Trigger,
    /// Gives the values of a `derived` field.
    Derived,
}

impl For {
    /// Every context that scripts run in.
    pub const ALL: [Self; 26] = [
        Self::BucketSelector,
        Self::Values,
        Self::Combine,
        Self::Init,
        Self::Map,
        Self::Reduce,
        Self::Token,
        Self::BucketScript,
        Self::Derived,
        Self::Field,
        Self::Filter,
        Self::Ingest,
        Self::Interval,
        Self::MovingFunction,
        Self::NumberSort,
        Self::Test,
        Self::Condition,
        Self::Score,
        Self::Heuristic,
        Self::Search,
        Self::Similarity,
        Self::SimilarityWeight,
        Self::StringSort,
        Self::TermsSet,
        Self::Trigger,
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
            Self::Values => "aggs",
            Self::Init => "aggs_init",
            Self::Map => "aggs_map",
            Self::Combine => "aggs_combine",
            Self::Reduce => "aggs_reduce",
            Self::BucketScript => "bucket_aggregation",
            Self::BucketSelector => "aggregation_selector",
            Self::MovingFunction => "moving-function",
            Self::Heuristic => "script_heuristic",
            Self::Similarity => "similarity",
            Self::SimilarityWeight => "similarity_weight",
            Self::Token => "analysis",
            Self::Interval => "interval",
            Self::Search => "search",
            Self::Trigger => "trigger",
            Self::Derived => "derived_field",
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
        let has_own = matches!(
            self,
            Self::Ingest
                | Self::Score
                | Self::MovingFunction
                | Self::Token
                | Self::Trigger
                | Self::Derived
        );
        has_own.then(|| self.name())
    }

    /// How many arguments `execute` has in the class that OpenSearch makes of such a script.
    fn arguments(self) -> usize {
        match self {
            Self::Similarity => 5,
            Self::SimilarityWeight => 3,
            Self::MovingFunction => 2,
            Self::Ingest
            | Self::Condition
            | Self::Search
            | Self::Score
            | Self::Heuristic
            | Self::Token
            | Self::Interval
            | Self::Trigger => 1,
            _ => 0,
        }
    }

    fn context(self) -> Context {
        let double = || Type::Num(Num::Double);
        let map = |name| (name, Type::class("Map"));
        let shown = |name, class| (name, Type::class(class));
        let mut variables = vec![map("params")];
        let gives = match self {
            Self::Test | Self::Field | Self::Values | Self::Combine | Self::Reduce => Type::Def,
            Self::Update | Self::Ingest | Self::Init | Self::Map | Self::Search | Self::Derived => {
                Type::Void
            }
            Self::Condition
            | Self::Filter
            | Self::BucketSelector
            | Self::Token
            | Self::Interval
            | Self::Trigger => Type::Bool,
            Self::Score
            | Self::NumberSort
            | Self::MovingFunction
            | Self::Heuristic
            | Self::Similarity
            | Self::SimilarityWeight => double(),
            Self::StringSort => Type::class("String"),
            Self::TermsSet | Self::BucketScript => Type::class("Number"),
        };
        match self {
            Self::Test | Self::BucketScript | Self::BucketSelector | Self::Heuristic => {}
            Self::MovingFunction => variables.push(("values", Type::Array(Box::new(double())))),
            Self::Update | Self::Ingest | Self::Condition | Self::Search => {
                variables.push(map("ctx"));
            }
            Self::Trigger => variables.push(shown("ctx", CTX)),
            Self::Init => variables.push(("state", Type::Def)),
            Self::Combine => variables.push(map("state")),
            Self::Reduce => variables.push(("states", Type::class("List"))),
            Self::Token => variables = vec![shown("token", facts::TOKEN)],
            Self::Interval => variables = vec![shown("interval", facts::INTERVAL)],
            Self::Similarity | Self::SimilarityWeight => {
                variables = vec![
                    shown("query", facts::QUERY),
                    shown("field", facts::FIELD),
                    shown("term", facts::TERM),
                ];
                if self == Self::Similarity {
                    variables.insert(0, ("weight", double()));
                    variables.push(shown("doc", facts::DOC));
                }
            }
            _ => variables.push(map("doc")),
        }
        match self {
            Self::Score | Self::NumberSort | Self::StringSort | Self::Map => {
                variables.push(("_score", double()));
            }
            Self::Values => variables.push(("_score", Type::class("Number"))),
            _ => {}
        }
        match self {
            Self::Values => variables.push(("_value", Type::Def)),
            Self::Map => variables.push(map("state")),
            _ => {}
        }
        if self == Self::Score {
            variables.push(("explanation", Type::class(EXPLANATION)));
        }
        Context {
            variables,
            gives,
            library: self.library(),
            arguments: self.arguments(),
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
    counts::compiled(context);
    let mut ready = ready();
    if ready.len() >= KEPT {
        let oldest = ready.iter().min_by_key(|(_, (used, _))| *used);
        if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
            ready.remove(&oldest);
            counts::evicted(oldest.0);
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
    let (value, _) = run_counted(script, name, given, help)?;
    Ok(value)
}

/// [`run_with`], and how many bytes the script took.
pub(crate) fn run_counted(
    script: &Script,
    name: &str,
    given: Vec<Value>,
    help: &dyn Fn(&str, &[Value]) -> Done,
) -> Result<(Value, usize), IndexError> {
    run_from(script, name, given, help, Instant::now())
}

/// [`run_counted`] with the time that it may take counted from `started`.
fn run_from(
    script: &Script,
    name: &str,
    given: Vec<Value>,
    help: &dyn Fn(&str, &[Value]) -> Done,
    started: Instant,
) -> Result<(Value, usize), IndexError> {
    let taken = Cell::default();
    let stop = || {
        if started.elapsed() > LONGEST {
            return Err(cancelled(compiled::too_long()));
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
        taken: &taken,
    };
    let result = script.run(given, &limits);
    let value = result.map_err(|report| failed::script(*report, name))?;
    Ok((value, taken.get()))
}

fn cancelled(why: String) -> Fault {
    thrown("TaskCancelledException", why)
}

/// A map of the `params` of a script, given as JSON, which it can change.
///
/// # Errors
///
/// `parse_exception` for what is no JSON.
pub fn params_of(params: &str) -> Result<Value, IndexError> {
    let params = node(params)?;
    let fields = params.fields().unwrap_or_default();
    Ok(json::object(fields, MapKind::Hash))
}

/// The `params` of a script, which it cannot change.
fn fixed(params: &str) -> Result<Value, IndexError> {
    let params = node(params)?;
    let fields = params.fields().unwrap_or_default();
    Ok(json::object(fields, MapKind::Fixed))
}

#[cfg(test)]
mod tests;
