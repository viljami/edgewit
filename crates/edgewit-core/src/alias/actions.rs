//! `POST /_aliases` (T-147): add, remove and `remove_index` actions, applied together or not at all.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/update-alias/>

use serde_json::Value;

use super::{Alias, KEYS, validate_name};
use crate::{
    catalog::{IndexMeta, Indices, check_blocks, glob_matches},
    data_stream::{self, aliases::Targets},
    error::{ErrorKind, IndexError},
    json_tree::{self, Field, Kind, Node, Pos},
    settings::Level,
    suggest,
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
/// `parse_exception` for an empty body, `illegal_argument_exception` for no actions or a missing index or alias, and
/// `x_content_parse_exception` for an unknown action or key.
pub fn parse_actions(body: &[u8]) -> Result<Vec<Action>, IndexError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(IndexError::parse("request body is required"));
    }
    let not_json = |why: String| {
        IndexError::of(
            ErrorKind::JsonParseException,
            format!("failed to parse the request body: {why}"),
        )
    };
    let text = str::from_utf8(body).map_err(|err| not_json(err.to_string()))?;
    let body = json_tree::parse(text).map_err(not_json)?;
    let mut actions: &[Node] = &[];
    for field in body.fields().unwrap_or_default() {
        if field.name != "actions" {
            return Err(suggest::unknown_field("aliases", field));
        }
        actions = match &field.value.kind {
            Kind::Array(items) => items,
            _ => std::slice::from_ref(&field.value),
        };
    }
    if actions.is_empty() {
        return Err(IndexError::illegal_argument("No action specified"));
    }
    actions.iter().map(parse_action).collect()
}

/// The error of `parser` for `why`, which it met in the value of its field `name`.
fn failed(parser: &str, name: &str, at: Pos, why: IndexError) -> IndexError {
    let what = format!("failed to parse field [{name}]");
    IndexError::x_content(at, parser, &what, Some(why))
}

fn parse_action(action: &Node) -> Result<Action, IndexError> {
    let Some(action) = action.fields().and_then(<[Field]>::first) else {
        return Err(IndexError::illegal_argument(
            "[alias_action] malformed action",
        ));
    };
    let (kind, at) = (action.name.as_str(), action.value.pos);
    if !matches!(kind, "add" | "remove" | "remove_index") {
        let why = suggest::unknown_field("alias_action", action);
        return Err(failed("aliases", "actions", at, why));
    }
    let fields = action.value.fields().ok_or_else(|| {
        let token = action.value.token();
        let what = format!("{kind} doesn't support values of type: {token}");
        let why = IndexError::x_content(at, "alias_action", &what, None);
        failed("aliases", "actions", at, why)
    })?;
    let mut indices = Vec::new();
    let mut aliases = Vec::new();
    let mut settings = Vec::new();
    let mut must_exist = None;
    for field in fields {
        let (key, value) = (&field.name, field.value.to_value());
        match key.as_str() {
            "index" => indices.push(string(key, &value)?),
            "indices" => indices.extend(strings(key, &value)?),
            "alias" if kind != "remove_index" => aliases.push(string(key, &value)?),
            "aliases" if kind != "remove_index" => aliases.extend(strings(key, &value)?),
            "must_exist" if kind == "remove" => must_exist = value.as_bool(),
            name if kind == "add" && KEYS.contains(&name) => settings.push((key, value)),
            _ => {
                let at = field.value.pos;
                let why = if key.starts_with("alias") && kind == "remove_index" {
                    let why = format!("[{key}] is unsupported for [REMOVE_INDEX]");
                    failed(kind, key, at, IndexError::illegal_argument(why))
                } else {
                    suggest::unknown_field(kind, field)
                };
                let why = failed("alias_action", kind, at, why);
                return Err(failed("aliases", "actions", at, why));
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
                alias.set(&aliases.join(","), key, &value)?;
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
                let mut targets = resolve(indices, targets)?;
                if targets.indices.is_empty() {
                    targets.streams.append(&mut targets.matched);
                }
                for index in &targets.indices {
                    if let Some(meta) = indices.get_mut(index) {
                        for name in aliases {
                            meta.aliases.insert(name.clone(), alias.clone());
                        }
                    }
                }
                for name in aliases {
                    data_stream::aliases::add(indices, &targets.streams, name, alias)?;
                }
                changed = true;
            }
            Action::Remove {
                indices: targets,
                aliases,
                must_exist,
            } => {
                let targets = resolve(indices, targets)?;
                let removed = remove(indices, &targets, aliases);
                if !removed && *must_exist == Some(true) {
                    return Err(IndexError::aliases_not_found(&aliases.join(",")));
                }
                if !removed && *must_exist != Some(false) {
                    missing.get_or_insert_with(|| aliases.join(","));
                }
                changed |= removed;
            }
            Action::RemoveIndex { indices: targets } => {
                let targets = resolve(indices, targets)?;
                if let Some(stream) = targets.streams.first() {
                    return Err(IndexError::not_found(stream));
                }
                let names: Vec<String> = targets.indices.into_iter().collect();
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

/// Removes the aliases matching any of `patterns` (names, `*` globs, `_all`) from each of `targets`. Returns whether
/// any was removed.
///
/// A data stream named as it is also loses those its template gave its backing indices.
pub(crate) fn remove(indices: &mut Indices, targets: &Targets, patterns: &[String]) -> bool {
    let picked = |alias: &str| {
        patterns
            .iter()
            .any(|pattern| pattern == "_all" || glob_matches(pattern, alias))
    };
    let mut removed = data_stream::aliases::remove(indices, &targets.streams, picked);
    removed |= data_stream::aliases::remove(indices, &targets.matched, picked);
    let backing = data_stream::aliases::backing(indices, &targets.streams);
    for name in targets.indices.iter().chain(&backing) {
        if let Some(meta) = indices.get_mut(name) {
            let before = meta.aliases.len();
            meta.aliases.retain(|alias, _| !picked(alias));
            removed |= meta.aliases.len() != before;
        }
    }
    removed
}

/// What an action's `index` or `indices` name: names, aliases or globs of indices, or data streams, but no backing index
/// of one.
fn resolve(indices: &Indices, targets: &[String]) -> Result<Targets, IndexError> {
    let mut found = Targets::default();
    for target in targets {
        let more = data_stream::aliases::targets(indices, target)?;
        found.indices.extend(more.indices);
        found.streams.extend(more.streams);
        found.matched.extend(more.matched);
        found.unmatched = found.unmatched.or(more.unmatched);
    }
    data_stream::check_no_alias(indices, &found.indices)?;
    check_targets(indices, &found)?;
    Ok(found)
}

/// Checks that every wildcard of `targets` matches something, and that no block refuses a change of their aliases.
///
/// # Errors
///
/// `index_not_found_exception` for the wildcard, or those of [`check_blocks`].
pub(crate) fn check_targets(indices: &Indices, targets: &Targets) -> Result<(), IndexError> {
    if let Some(glob) = &targets.unmatched {
        return Err(IndexError::not_found(glob));
    }
    let mut names = data_stream::aliases::backing(indices, &targets.streams);
    names.extend(targets.indices.iter().cloned());
    check_blocks(indices, &names, Level::Placement)
}

#[cfg(test)]
mod tests;
