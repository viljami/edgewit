//! A script in the settings of an index, such as `index.similarity.my.script.source`.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{Definition, node, read};
use crate::{error::IndexError, java_hash, template::body::nest};

/// The script that `settings` define, whose keys start with `name` and a dot. The errors for it show places in the JSON that
/// OpenSearch writes of them.
///
/// # Errors
///
/// 400 for one that OpenSearch refuses, also for none.
pub(crate) fn of_settings<'a>(
    name: &str,
    settings: impl Iterator<Item = (&'a str, Value)>,
) -> Result<Definition, IndexError> {
    let own = settings.filter_map(|(key, value)| {
        let key = key.strip_prefix(name)?.strip_prefix('.')?;
        Some((key.to_owned(), value))
    });
    let mut json = String::new();
    write(&mut json, &nest(&own.collect::<BTreeMap<_, _>>()));
    read(&node(&json)?).map_err(|stopped| *stopped.error)
}

/// Writes `value` with its fields in the order of a Java `HashMap`.
fn write(to: &mut String, value: &Value) {
    let Value::Object(map) = value else {
        to.push_str(&value.to_string());
        return;
    };
    to.push('{');
    for (at, (name, value)) in java_hash::entries(map).into_iter().enumerate() {
        if at > 0 {
            to.push(',');
        }
        to.push_str(&Value::from(name).to_string());
        to.push(':');
        write(to, value);
    }
    to.push('}');
}
