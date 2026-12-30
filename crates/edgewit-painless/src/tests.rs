//! Runs scripts with the parameters that OpenSearch had when its answers were recorded.

mod answers;
mod counts;
mod kept;
mod libraries;
mod limits;
mod matrix;
mod memory;
mod objects;
mod words;

use std::cell::Cell;

use crate::{
    Report, Script,
    check::Context,
    map::{Kept, Map},
    run::Limits,
    types::Type,
    value::{MapKind, Value, compare, show},
};

fn map(of: Vec<(&str, Value)>) -> Map {
    let mut map = Map::new(Kept::Hashed);
    for (key, value) in of {
        map.put(Value::text(key), value, &mut compare).unwrap();
    }
    map
}

fn params() -> Value {
    let inner = map(vec![("x", Value::Int(1)), ("y", Value::text("z"))]);
    let list = [1, 2, 3].map(Value::Int).to_vec();
    let params = map(vec![
        ("a", Value::Int(3)),
        ("b", Value::Double(2.5)),
        ("l", Value::Long(5_000_000_000)),
        ("s", Value::text("text")),
        ("n", Value::Null),
        ("t", Value::Bool(true)),
        ("list", Value::list(list)),
        ("map", Value::map(MapKind::Hash, inner)),
    ]);
    Value::map(MapKind::Fixed, params)
}

/// The context of `_scripts/painless/_execute`: a script gets `params` and gives anything.
pub(super) fn context() -> Context {
    Context {
        library: None,
        arguments: 0,
        variables: vec![("params", Type::class("Map"))],
        gives: Type::Def,
    }
}

/// What `script` gives, as a text, with at most `bytes` of memory.
pub(super) fn within(script: &str, bytes: usize) -> Result<String, Box<Report>> {
    run_in(&context(), script, bytes)
}

/// [`within`] for a script of another `context`.
pub(super) fn run_in(context: &Context, script: &str, bytes: usize) -> Result<String, Box<Report>> {
    let stop = || Ok(());
    let limits = Limits {
        bytes,
        stop: &stop,
        help: &|name, _| Ok(Value::text(name)),
        taken: &Cell::default(),
    };
    let script = Script::new(script, context)?;
    script
        .run(vec![params()], &limits)
        .map(|value| show(&value))
}

pub(super) fn run(script: &str) -> Result<String, Box<Report>> {
    within(script, 100_000_000)
}

/// Runs `test` with the stack of a thread of the server.
pub(super) fn deep(test: impl FnOnce() + Send + 'static) {
    let name = std::thread::current().name().unwrap_or_default().to_owned();
    let thread = std::thread::Builder::new().name(name).stack_size(16 << 20);
    thread.spawn(test).unwrap().join().unwrap();
}
