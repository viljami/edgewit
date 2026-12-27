//! `POST /_data_stream/_modify` (ADR 0400): existing indices become backing indices of a data stream, or stop being
//! some, all actions together or none.

use std::collections::{BTreeMap, BTreeSet};

use super::{Backing, exists, members};
use crate::{
    catalog::{IndexMeta, Indices},
    error::IndexError,
    fields,
    json_tree::{Kind, Node, Pos},
    mapping::FieldType,
    search::{
        params::{refused, required},
        request,
    },
    suggest,
};

/// The release that brought it: an older node does not know that a stream may have indices with names of their own.
pub const SINCE: (u64, u64) = (25, 5);

const ACTION: &str = "data_stream_action";
const ADD: &str = "add_backing_index";
const REMOVE: &str = "remove_backing_index";

/// One action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Whether the index joins the stream; otherwise it leaves.
    pub adds: bool,
    pub stream: String,
    pub index: String,
}

/// Why an action cannot be read, and where.
type Wrong = Box<(IndexError, Pos)>;

/// The actions in `body`.
///
/// # Errors
///
/// OpenSearch's for a body without actions, and for an action that is none.
pub fn parse(body: &[u8]) -> Result<Vec<Change>, IndexError> {
    let body = request::body(body)?.ok_or_else(|| IndexError::parse("request body is required"))?;
    let mut changes = Vec::new();
    for field in body.fields().unwrap_or_default() {
        match &field.value.kind {
            Kind::Array(actions) if field.name == "actions" => {
                for action in actions {
                    changes.push(read(action)?);
                }
            }
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "unexpected field [{}], only [actions] is supported",
                    field.name
                )));
            }
        }
    }
    if changes.is_empty() {
        let why = "at least one data stream action must be specified";
        return Err(IndexError::validation(why));
    }
    Ok(changes)
}

fn read(action: &Node) -> Result<Change, IndexError> {
    let Some(fields) = action.fields() else {
        let what = format!("Expected START_OBJECT but was: {}", action.token());
        return Err(IndexError::x_content(action.pos, ACTION, &what, None));
    };
    // As in OpenSearch, the last one counts.
    let mut change = None;
    for field in fields {
        if field.name != ADD && field.name != REMOVE {
            return Err(suggest::unknown_among(ACTION, field, &[ADD, REMOVE]));
        }
        if !matches!(field.value.kind, Kind::Object(_)) {
            return Err(refused(ACTION, field));
        }
        let read = named(&field.name, &field.value).map_err(|wrong| {
            let (why, at) = *wrong;
            let what = format!("failed to parse field [{}]", field.name);
            IndexError::x_content(at, ACTION, &what, Some(why))
        })?;
        change = Some(read);
    }
    change.ok_or_else(|| {
        IndexError::illegal_argument(format!("an action needs [{ADD}] or [{REMOVE}]"))
    })
}

/// The stream and the index of the action `verb`.
fn named(verb: &str, action: &Node) -> Result<Change, Wrong> {
    let (mut stream, mut index) = (None, None);
    for field in action.fields().unwrap_or_default() {
        let at = field.value.pos;
        let place = match field.name.as_str() {
            "data_stream" => &mut stream,
            "index" => &mut index,
            _ => {
                let why = suggest::unknown_among(verb, field, &["data_stream", "index"]);
                return Err(Box::new((why, at)));
            }
        };
        let Kind::String(name) = &field.value.kind else {
            return Err(Box::new((refused(verb, field), at)));
        };
        *place = Some(name.clone());
    }
    let missing = |why| Box::new((why, action.closes()));
    Ok(Change {
        adds: verb == ADD,
        stream: required(stream, "data_stream").map_err(missing)?,
        index: required(index, "index").map_err(missing)?,
    })
}

/// Applies `changes` to `indices` in order.
///
/// # Errors
///
/// `illegal_argument_exception` in OpenSearch's words, for the first action that cannot be done or an index that would
/// belong to two streams.
pub(crate) fn apply(indices: &mut Indices, changes: &[Change]) -> Result<(), IndexError> {
    let mut streams: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for Change {
        adds,
        stream,
        index,
    } in changes
    {
        if !exists(indices, stream) {
            return Err(IndexError::illegal_argument(format!(
                "data stream [{stream}] not found"
            )));
        }
        let present = || members(indices, stream);
        let names = streams
            .entry(stream)
            .or_insert_with(|| present().iter().map(|meta| meta.name.clone()).collect());
        if *adds {
            check_joins(indices, stream, index)?;
            names.insert(index.clone());
            continue;
        }
        if !names.contains(index) {
            return Err(IndexError::illegal_argument(format!(
                "index [{index}] is not part of data stream [{stream}]"
            )));
        }
        let is_last = names.len() == 1;
        if is_last || present().last().is_some_and(|meta| meta.name == *index) {
            let why = if is_last {
                "last backing index; delete the data stream instead"
            } else {
                "write index"
            };
            return Err(IndexError::illegal_argument(format!(
                "cannot remove backing index [{index}] of data stream [{stream}] because it is the {why}"
            )));
        }
        names.remove(index);
    }
    let owners = owners(indices, &streams)?;
    let backings: BTreeMap<&str, Backing> = streams
        .keys()
        .filter_map(|stream| {
            let newest = members(indices, stream).pop()?;
            Some((*stream, newest.data_stream.clone()?))
        })
        .collect();
    for meta in indices.values_mut() {
        let owner = owners.get(&meta.name).map(String::as_str);
        if owner != meta.stream() {
            meta.move_to(owner.and_then(|owner| backings.get(owner)).cloned());
        }
    }
    Ok(())
}

/// Checks that `index` exists and has the timestamp field of `stream`.
fn check_joins(indices: &Indices, stream: &str, index: &str) -> Result<(), IndexError> {
    let Some(meta) = indices.get(index) else {
        return Err(IndexError::illegal_argument(format!(
            "index [{index}] not found"
        )));
    };
    let backing = members(indices, stream)
        .pop()
        .and_then(|newest| newest.data_stream.as_ref());
    let field = backing.map_or(super::TIMESTAMP, |backing| &backing.timestamp_field);
    if matches!(
        fields::lookup(&meta.mappings, field),
        Some(FieldType::Date(_) | FieldType::DateNanos(_))
    ) {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "index [{index}] cannot be added as a backing index because it does not have a [{field}] field mapped as a \
         date type"
    )))
}

/// The stream of each backing index, once the `changed` streams have the indices given.
fn owners(
    indices: &Indices,
    changed: &BTreeMap<&str, BTreeSet<String>>,
) -> Result<BTreeMap<String, String>, IndexError> {
    let unchanged = indices.values().filter_map(|meta| {
        let stream = meta.stream()?;
        (!changed.contains_key(stream)).then_some((stream, &meta.name))
    });
    let mut belongs: BTreeSet<(&str, &String)> = unchanged.collect();
    for (stream, names) in changed {
        belongs.extend(names.iter().map(|name| (*stream, name)));
    }
    let mut owners: BTreeMap<String, String> = BTreeMap::new();
    for (stream, name) in belongs {
        if let Some(other) = owners.insert(name.clone(), stream.to_owned()) {
            return Err(IndexError::illegal_argument(format!(
                "index [{name}] cannot be a backing index of more than one data stream, but is claimed by [{other}] \
                 and [{stream}]"
            )));
        }
    }
    Ok(owners)
}

impl IndexMeta {
    /// Makes this the backing index that `backing` describes, or an index of its own.
    fn move_to(&mut self, backing: Option<Backing>) {
        if let Some(left) = self.data_stream.take() {
            self.aliases
                .retain(|name, _| !left.aliases.contains_key(name));
        }
        self.settings.hide(backing.is_some());
        self.data_stream = backing;
        self.give_all();
    }
}

#[cfg(test)]
mod tests;
