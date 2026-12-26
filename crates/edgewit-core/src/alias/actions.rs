//! `POST /_aliases` (T-147): add, remove and `remove_index` actions, applied together or not at all.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/update-alias/>

use super::{
    Alias,
    entry::{self, Entry, Verb},
    validate_name,
};
use crate::{
    catalog::{IndexMeta, Indices, check_blocks, glob_matches},
    data_stream::{self, aliases::Targets},
    error::{ErrorKind, IndexError},
    json_tree::{self, Kind, Node, Pos},
    search::params::{item, refused},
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
    let mut actions = Vec::new();
    let Some(fields) = body.fields() else {
        let what = format!("Expected START_OBJECT but was: {}", body.token());
        return Err(IndexError::x_content(body.pos, "aliases", &what, None));
    };
    for field in fields {
        if field.name != "actions" {
            return Err(suggest::unknown_field("aliases", field));
        }
        let given = match &field.value.kind {
            Kind::Array(items) => items,
            Kind::Object(_) => std::slice::from_ref(&field.value),
            _ => return Err(refused("aliases", field)),
        };
        // What an action lacks shows once all are read.
        let entries = given.iter().map(read).collect::<Result<Vec<_>, _>>()?;
        for entry in entries {
            let lacks = |what| misread((IndexError::illegal_argument(what), field.value.closes()));
            if entry.indices.is_empty() {
                return Err(lacks("One of [index] or [indices] is required"));
            }
            if entry.verb != Verb::RemoveIndex && entry.aliases.is_empty() {
                return Err(lacks("One of [alias] or [aliases] is required"));
            }
            actions.push(entry);
        }
    }
    if actions.is_empty() {
        return Err(IndexError::illegal_argument("No action specified"));
    }
    actions.into_iter().map(build).collect()
}

fn misread((why, at): (IndexError, Pos)) -> IndexError {
    let what = "failed to parse field [actions]";
    IndexError::x_content(at, "aliases", what, Some(why))
}

fn read(action: &Node) -> Result<Entry, IndexError> {
    if let (Kind::Array(_), Err(why)) = (&action.kind, item(action)) {
        return Err(misread((why, action.pos)));
    }
    entry::read(action).map_err(|wrong| misread((*wrong.why, wrong.at)))
}

fn build(entry: Entry) -> Result<Action, IndexError> {
    let Entry {
        verb,
        indices,
        aliases,
        settings,
        must_exist,
    } = entry;
    Ok(match verb {
        Verb::Add => {
            for name in &aliases {
                validate_name(name)?;
            }
            Action::Add {
                alias: Alias::of(&aliases, &settings)?,
                indices,
                aliases,
            }
        }
        Verb::Remove => Action::Remove {
            indices,
            aliases,
            must_exist,
        },
        Verb::RemoveIndex => Action::RemoveIndex { indices },
    })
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
