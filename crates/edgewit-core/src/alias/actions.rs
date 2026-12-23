//! `POST /_aliases` (T-147): add, remove and `remove_index` actions, applied together or not at all.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/update-alias/>

use std::collections::BTreeSet;

use serde_json::Value;

use super::{Alias, validate_name};
use crate::{
    catalog::{IndexMeta, Indices, Reach, check_blocks, glob_matches, resolve_in},
    data_stream,
    error::{ErrorKind, IndexError},
    settings::Level,
};

/// One action of `POST /_aliases`.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Add {
        indices: Vec<String>,
        aliases: Vec<String>,
        alias: Alias,
    },
    Remove {
        indices: Vec<String>,
        aliases: Vec<String>,
        must_exist: Option<bool>,
    },
    RemoveIndex {
        indices: Vec<String>,
    },
}

/// Parses a `POST /_aliases` body.
///
/// # Errors
///
/// `parse_exception` for an empty body, `illegal_argument_exception` for no actions, an unknown action or key, or a
/// missing index or alias.
pub fn parse_actions(body: &[u8]) -> Result<Vec<Action>, IndexError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(IndexError::parse("request body is required"));
    }
    let body: Value = serde_json::from_slice(body).map_err(|err| {
        IndexError::of(
            ErrorKind::JsonParseException,
            format!("failed to parse the request body: {err}"),
        )
    })?;
    let actions = match body.get("actions") {
        Some(Value::Array(actions)) => actions.as_slice(),
        Some(action @ Value::Object(_)) => std::slice::from_ref(action),
        _ => &[],
    };
    if actions.is_empty() {
        return Err(IndexError::illegal_argument("No action specified"));
    }
    actions.iter().map(parse_action).collect()
}

fn parse_action(action: &Value) -> Result<Action, IndexError> {
    let Some((kind, fields)) = action
        .as_object()
        .and_then(|object| object.iter().next())
        .and_then(|(kind, fields)| Some((kind.as_str(), fields.as_object()?)))
    else {
        return Err(IndexError::illegal_argument(
            "[alias_action] malformed action",
        ));
    };
    if !matches!(kind, "add" | "remove" | "remove_index") {
        return Err(IndexError::illegal_argument(format!(
            "[alias_action] unknown field [{kind}]"
        )));
    }
    let mut indices = Vec::new();
    let mut aliases = Vec::new();
    let mut settings = Vec::new();
    let mut must_exist = None;
    for (key, value) in fields {
        match key.as_str() {
            "index" => indices.push(string(key, value)?),
            "indices" => indices.extend(strings(key, value)?),
            "alias" if kind != "remove_index" => aliases.push(string(key, value)?),
            "aliases" if kind != "remove_index" => aliases.extend(strings(key, value)?),
            "must_exist" if kind == "remove" => must_exist = value.as_bool(),
            _ if kind == "add" => settings.push((key, value)),
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "[{kind}] unknown field [{key}]"
                )));
            }
        }
    }
    if indices.is_empty() {
        return Err(IndexError::illegal_argument(
            "One of [index] or [indices] is required",
        ));
    }
    if kind != "remove_index" && aliases.is_empty() {
        return Err(IndexError::illegal_argument(
            "One of [alias] or [aliases] is required",
        ));
    }
    Ok(match kind {
        "add" => {
            for name in &aliases {
                validate_name(name)?;
            }
            let mut alias = Alias::default();
            for (key, value) in settings {
                alias.set(&aliases.join(","), key, value)?;
            }
            Action::Add {
                indices,
                aliases,
                alias,
            }
        }
        "remove" => Action::Remove {
            indices,
            aliases,
            must_exist,
        },
        _ => Action::RemoveIndex { indices },
    })
}

fn string(key: &str, value: &Value) -> Result<String, IndexError> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| IndexError::illegal_argument(format!("[{key}] must be a string")))
}

fn strings(key: &str, value: &Value) -> Result<Vec<String>, IndexError> {
    match value {
        Value::Array(items) => items.iter().map(|item| string(key, item)).collect(),
        other => Ok(vec![string(key, other)?]),
    }
}

/// Applies `actions` to `indices` in order. `check_deletable` vets the indices a `remove_index` deletes. Returns the
/// deleted indices.
///
/// # Errors
///
/// `index_not_found_exception` for an action's missing index; `aliases_not_found_exception` when a remove with
/// `must_exist: true` finds nothing, or when no action changed anything and a remove found nothing; the errors of
/// `check_deletable`, [`check_blocks`] and [`super::check`].
pub fn apply(
    indices: &mut Indices,
    actions: &[Action],
    check_deletable: impl Fn(&[String]) -> Result<(), IndexError>,
) -> Result<Vec<IndexMeta>, IndexError> {
    let mut deleted = Vec::new();
    let mut changed = false;
    let mut missing = None;
    for action in actions {
        match action {
            Action::Add {
                indices: targets,
                aliases,
                alias,
            } => {
                let names = resolve_list(indices, targets)?;
                check_blocks(indices, &names, Level::MetadataWrite)?;
                for index in names {
                    if let Some(meta) = indices.get_mut(&index) {
                        for name in aliases {
                            meta.aliases.insert(name.clone(), alias.clone());
                        }
                    }
                }
                changed = true;
            }
            Action::Remove {
                indices: targets,
                aliases,
                must_exist,
            } => {
                let names = resolve_list(indices, targets)?;
                check_blocks(indices, &names, Level::MetadataWrite)?;
                let removed = remove(indices, &names, aliases);
                if !removed && *must_exist == Some(true) {
                    return Err(IndexError::aliases_not_found(&aliases.join(",")));
                }
                if !removed && *must_exist != Some(false) {
                    missing.get_or_insert_with(|| aliases.join(","));
                }
                changed |= removed;
            }
            Action::RemoveIndex { indices: targets } => {
                let names = resolve_list(indices, targets)?;
                check_blocks(indices, &names, Level::MetadataWrite)?;
                check_deletable(&names)?;
                deleted.extend(names.iter().filter_map(|name| indices.remove(name)));
                changed = true;
            }
        }
    }
    if let (false, Some(names)) = (changed, missing) {
        return Err(IndexError::aliases_not_found(&names));
    }
    super::check(indices)?;
    Ok(deleted)
}

/// Removes the aliases matching any of `patterns` (names, `*` globs, `_all`) from each of `names`. Returns whether
/// any was removed.
pub(crate) fn remove(indices: &mut Indices, names: &[String], patterns: &[String]) -> bool {
    let mut removed = false;
    for name in names {
        if let Some(meta) = indices.get_mut(name) {
            let before = meta.aliases.len();
            meta.aliases.retain(|alias, _| {
                !patterns
                    .iter()
                    .any(|pattern| pattern == "_all" || glob_matches(pattern, alias))
            });
            removed |= meta.aliases.len() != before;
        }
    }
    removed
}

/// The indices an action's `index` or `indices` name: names, aliases or globs, but no backing index of a data stream.
fn resolve_list(indices: &Indices, targets: &[String]) -> Result<Vec<String>, IndexError> {
    let mut names = BTreeSet::new();
    for target in targets {
        names.extend(resolve_in(indices, target, Reach::Aliases)?);
    }
    data_stream::check_no_alias(indices, &names)?;
    Ok(names.into_iter().collect())
}
