//! `EDGEWIT_*` environment variables: `EDGEWIT_` + the dotted key in upper case, `__` per nesting level (spec §6).

use std::collections::HashMap;

use toml::{Table, Value};

use super::{ConfigError, KEYS};

const PREFIX: &str = "EDGEWIT_";
/// Names the config file; not a key.
const CONFIG: &str = "EDGEWIT_CONFIG";
/// Read by auth (spec §6), never part of the config and never echoed.
const AUTH_TOKEN: &str = "EDGEWIT_AUTH_TOKEN";
/// The numeric and boolean keys; every other key in `KEYS` is a string or a path.
const TOML_TYPED_KEYS: &[&str] = &[
    "writer_memory_mb",
    "limits.max_body_bytes",
    "limits.max_concurrent_streams",
    "auth.enabled",
    "retention.check_interval_secs",
    "ism.job_interval_secs",
];

/// The config file path from `EDGEWIT_CONFIG`.
pub(super) fn config_path(env: &[(String, String)]) -> Option<String> {
    env.iter()
        .find(|(name, _)| name == CONFIG)
        .map(|(_, value)| value.clone())
}

/// Sets each `EDGEWIT_*` variable's key in `table`. Returns the variable that set each dotted key.
pub(super) fn apply(
    env: &[(String, String)],
    table: &mut Table,
) -> Result<HashMap<String, String>, ConfigError> {
    let mut vars: Vec<&(String, String)> = env
        .iter()
        .filter(|(name, _)| name.starts_with(PREFIX) && name != CONFIG && name != AUTH_TOKEN)
        .collect();
    vars.sort();
    let mut sources = HashMap::new();
    for (name, raw) in vars {
        let key = KEYS
            .iter()
            .find(|key| var_name(key) == *name)
            .ok_or_else(|| ConfigError(format!("unknown environment variable: {name}")))?;
        if raw.is_empty() {
            return Err(ConfigError(format!("{name} is set but empty")));
        }
        set(table, key, parse(key, raw));
        sources.insert((*key).to_owned(), name.clone());
    }
    Ok(sources)
}

/// A variable's value for `key`. An env value is always text, so string and path keys take it verbatim
/// (`EDGEWIT_AUTH__BASIC_USERNAME=123` is the user "123"); only numeric and boolean keys parse it as TOML, so a wrong
/// type still fails deserialization with the key's error.
fn parse(key: &str, raw: &str) -> Value {
    TOML_TYPED_KEYS
        .contains(&key)
        .then(|| raw.parse().ok())
        .flatten()
        .unwrap_or_else(|| Value::String(raw.to_owned()))
}

/// The variable for a dotted key: `log.level` → `EDGEWIT_LOG__LEVEL`.
fn var_name(key: &str) -> String {
    format!("{PREFIX}{}", key.replace('.', "__").to_uppercase())
}

/// Sets the dotted `key` in `table`, creating (or replacing non-table) parents.
fn set(table: &mut Table, key: &str, value: Value) {
    match key.split_once('.') {
        None => {
            table.insert(key.to_owned(), value);
        }
        Some((head, rest)) => {
            let parent = table
                .entry(head)
                .or_insert_with(|| Value::Table(Table::new()));
            if !parent.is_table() {
                *parent = Value::Table(Table::new());
            }
            if let Value::Table(parent) = parent {
                set(parent, rest, value);
            }
        }
    }
}
