//! Data streams (ADR 0130): a name whose documents live in hidden backing indices, `.ds-<name>-<generation>`. A stream
//! has no record of its own: each backing index says which stream it belongs to ([`Backing`]), so the catalog stays one
//! list of indices and a change of a stream commits with them (ADR 0005). The newest backing index takes the writes and
//! cannot be deleted alone, so a stream always has one, and its generation is that index's.
//! <https://docs.opensearch.org/3.10/im-plugin/data-streams/>

pub mod aliases;
pub mod modify;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    alias::{self, Alias},
    catalog::{Added, IndexMeta, Indices, added, glob_matches, parts},
    error::{ErrorKind, IndexError, ResourceType},
    fields,
    mapping::{FieldType, Mappings},
    name,
};

/// The timestamp field of a stream whose template names none.
pub const TIMESTAMP: &str = "@timestamp";

/// What a backing index knows of its stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backing {
    pub stream: String,
    /// The `date` field every document has once.
    pub timestamp_field: String,
    /// The aliases of the stream, which the index has too ([`aliases`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aliases: BTreeMap<String, Alias>,
}

/// A data stream: its backing indices, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    pub name: String,
    pub timestamp_field: String,
    pub indices: Vec<IndexMeta>,
}

impl Stream {
    /// The number of its newest backing index.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.indices
            .last()
            .and_then(|meta| generation(&meta.name))
            .unwrap_or(1)
    }
}

/// What the name of a backing index starts with.
pub const PREFIX: &str = ".ds-";

/// The name of backing index number `generation` of `stream`.
#[must_use]
pub fn backing_name(stream: &str, generation: u64) -> String {
    format!("{PREFIX}{stream}-{generation:06}")
}

fn generation(index: &str) -> Option<u64> {
    index.rsplit_once('-')?.1.parse().ok()
}

/// The generation of a backing index; `None`, which is before all others, for one with a name of its own ([`modify`]).
fn number(meta: &IndexMeta) -> Option<u64> {
    let stream = meta.stream()?;
    generation(&meta.name).filter(|_| is_backing_name(&meta.name, stream))
}

/// Whether the index `name` can be a backing index of `stream`.
#[must_use]
pub fn is_backing_name(name: &str, stream: &str) -> bool {
    generation(name).is_some_and(|number| backing_name(stream, number) == name)
}

/// The stream that the index `name` could be a backing index of, by its name.
#[must_use]
pub fn stream_of(name: &str) -> Option<&str> {
    let (stream, _) = name.strip_prefix(PREFIX)?.rsplit_once('-')?;
    is_backing_name(name, stream).then_some(stream)
}

/// The backing indices of the stream `name`, oldest first; none when there is no such stream.
#[must_use]
pub fn members<'a>(indices: &'a Indices, name: &str) -> Vec<&'a IndexMeta> {
    let mut members: Vec<&IndexMeta> = indices
        .values()
        .filter(|meta| meta.stream() == Some(name))
        .collect();
    members.sort_by_key(|meta| number(meta));
    members
}

/// Whether `name` is a data stream.
#[must_use]
pub fn exists(indices: &Indices, name: &str) -> bool {
    indices.values().any(|meta| meta.stream() == Some(name))
}

/// The backing index that takes the writes to the stream `name`.
#[must_use]
pub fn write_index<'a>(indices: &'a Indices, name: &str) -> Option<&'a IndexMeta> {
    members(indices, name).pop()
}

/// The stream whose writes go to `meta`.
#[must_use]
pub fn written_through<'a>(indices: &Indices, meta: &'a IndexMeta) -> Option<&'a str> {
    let stream = meta.stream()?;
    (write_index(indices, stream)?.name == meta.name).then_some(stream)
}

/// The streams `names` selects, by name: a comma list of names and `*` globs, or `_all`; every stream when `None`.
///
/// # Errors
///
/// `index_not_found_exception` for the first name that is neither a glob, a stream nor an index.
pub fn select(indices: &Indices, names: Option<&str>) -> Result<Vec<Stream>, IndexError> {
    let mut streams: BTreeMap<&str, Vec<&IndexMeta>> = BTreeMap::new();
    for meta in indices.values() {
        if let Some(name) = meta.stream() {
            streams.entry(name).or_default().push(meta);
        }
    }
    if let Some(names) = names {
        let missing = parts(names).map(|part| part.text).find(|part| {
            !(is_glob(part)
                || streams.contains_key(*part)
                || indices.contains_key(*part)
                || alias::exists(indices, part))
        });
        if let Some(missing) = missing {
            return Err(IndexError::not_found(missing));
        }
        streams.retain(|name, _| names_stream(names, name));
    }
    Ok(streams
        .into_iter()
        .map(|(name, mut members)| {
            members.sort_by_key(|meta| number(meta));
            Stream {
                name: name.to_owned(),
                timestamp_field: members
                    .iter()
                    .find_map(|meta| meta.data_stream.as_ref())
                    .map_or_else(String::new, |backing| backing.timestamp_field.clone()),
                indices: members.into_iter().cloned().collect(),
            }
        })
        .collect())
}

/// Whether `expr`, a comma list, names the data stream `stream`.
#[must_use]
pub fn names_stream(expr: &str, stream: &str) -> bool {
    let reaches = |part: Added<'_>| glob_matches(part.text, stream) && part.keeps_name(stream);
    added(expr).into_iter().any(reaches)
}

fn is_glob(part: &str) -> bool {
    part == "_all" || part.contains('*')
}

/// Checks `stream` for `PUT /_data_stream/{name}`: OpenSearch's rules for index names, and no leading dot.
///
/// # Errors
///
/// `illegal_argument_exception` naming the first rule it breaks, or `invalid_index_name_exception` when only the name
/// of its backing index is too long.
pub fn validate(stream: &str) -> Result<(), IndexError> {
    let refuse = |why: &str| IndexError::illegal_argument(format!("data_stream [{stream}] {why}"));
    if let Some(why) = name::broken_rule(stream) {
        return Err(refuse(&why));
    }
    if stream.starts_with('.') {
        return Err(refuse("must not start with '.'"));
    }
    name::validate(&backing_name(stream, 1)).map_err(|error| IndexError {
        index_uuid: Some("_na_".to_owned()),
        ..error
    })
}

/// Checks that the new backing index `meta` can start the stream it names.
///
/// # Errors
///
/// `resource_already_exists_exception` when the stream exists, `illegal_state_exception` when an index or alias has its
/// name, and OpenSearch's `status_exception` when its backing index exists.
pub(crate) fn check_new(indices: &Indices, meta: &IndexMeta) -> Result<(), IndexError> {
    let Some(stream) = meta.stream() else {
        return Ok(());
    };
    if exists(indices, stream) {
        return Err(already_exists(stream));
    }
    if let Some(existing) = indices.get(&meta.name) {
        return Err(IndexError::of(
            ErrorKind::RefusedStatusException,
            format!(
                "data stream could not be created because backing index [{}] already exists",
                meta.name
            ),
        )
        .rooted_in(IndexError::already_exists_with_uuid(
            &existing.name,
            &existing.uuid,
        )));
    }
    check_name(indices, stream)
}

/// OpenSearch's refusal to create the stream `name` again.
#[must_use]
pub(crate) fn already_exists(name: &str) -> IndexError {
    IndexError::of(
        ErrorKind::ResourceAlreadyExistsException,
        format!("data_stream [{name}] already exists"),
    )
}

/// Checks that no index or alias has the name of the stream `stream`.
fn check_name(indices: &Indices, stream: &str) -> Result<(), IndexError> {
    if indices.contains_key(stream) {
        return Err(duplicate(&format!(
            "data stream [{stream}] conflicts with index"
        )));
    }
    let members: Vec<String> = alias::members(indices, stream)
        .iter()
        .map(|meta| format!("{}/{}", meta.name, meta.uuid))
        .collect();
    if members.is_empty() {
        return Ok(());
    }
    Err(duplicate(&format!(
        "{stream} (alias of [{}]) conflicts with data stream",
        members.join(", ")
    )))
}

fn duplicate(which: &str) -> IndexError {
    IndexError::of(
        ErrorKind::IllegalStateException,
        format!(
            "index, alias, and data stream names need to be unique, but the following duplicates were found [{which}]"
        ),
    )
}

/// Checks that no index or alias took the name of a stream, or of a backing index it may get later.
///
/// # Errors
///
/// `illegal_state_exception`.
pub(crate) fn check_names(indices: &Indices) -> Result<(), IndexError> {
    let mut streams: BTreeMap<&str, u64> = BTreeMap::new();
    for meta in indices.values() {
        if let Some(stream) = meta.stream() {
            let newest = streams.entry(stream).or_default();
            *newest = number(meta).unwrap_or(0).max(*newest);
        }
    }
    streams.into_iter().try_for_each(|(stream, newest)| {
        check_name(indices, stream)?;
        check_later(indices, stream, newest)
    })
}

/// Checks that no index or alias is named as a backing index of `stream` after number `newest`.
fn check_later(indices: &Indices, stream: &str, newest: u64) -> Result<(), IndexError> {
    let prefix = format!("{PREFIX}{stream}-");
    let taken: BTreeSet<&str> = indices
        .values()
        .flat_map(|meta| std::iter::once(&meta.name).chain(meta.aliases.keys()))
        .map(String::as_str)
        .filter(|name| {
            name.strip_prefix(&prefix)
                .and_then(|number| number.parse::<u64>().ok())
                .is_some_and(|number| number > newest)
        })
        .collect();
    let Some(first) = taken.first() else {
        return Ok(());
    };
    Err(IndexError::of(
        ErrorKind::IllegalStateException,
        format!(
            "data stream [{stream}] could create backing indices that conflict with {} existing index(s) or alias(s) \
             including '{first}'",
            taken.len()
        ),
    ))
}

/// Checks that none of `names` is a backing index, before an action on their aliases.
///
/// # Errors
///
/// `illegal_argument_exception` naming the indices and their streams.
pub(crate) fn check_no_alias(
    indices: &Indices,
    names: &BTreeSet<String>,
) -> Result<(), IndexError> {
    let backing: Vec<(&str, &str)> = names
        .iter()
        .filter_map(|name| Some((name.as_str(), indices.get(name)?.stream()?)))
        .collect();
    if backing.is_empty() {
        return Ok(());
    }
    let list = |pick: fn(&(&str, &str)) -> String| {
        let mut names: Vec<String> = backing.iter().map(pick).collect();
        names.dedup();
        names.join(", ")
    };
    Err(IndexError::illegal_argument(format!(
        "The provided expressions [{}] match a backing index belonging to data stream [{}]. Data streams and their \
         backing indices don't support aliases.",
        list(|(index, _)| (*index).to_owned()),
        list(|(_, stream)| (*stream).to_owned())
    )))
}

/// Checks that deleting `names` leaves every stream its newest backing index.
///
/// # Errors
///
/// `illegal_argument_exception` for the first index that takes a stream's writes.
pub(crate) fn check_deletable(indices: &Indices, names: &[String]) -> Result<(), IndexError> {
    for meta in names.iter().filter_map(|name| indices.get(name)) {
        if let Some(stream) = written_through(indices, meta) {
            return Err(IndexError::illegal_argument(format!(
                "index [{}] is the write index for data stream [{stream}] and cannot be deleted",
                meta.name
            )));
        }
    }
    Ok(())
}

/// Checks that none of `names` takes a stream's writes, before they are closed.
///
/// # Errors
///
/// `illegal_argument_exception` naming them.
pub(crate) fn check_closable(indices: &Indices, names: &[String]) -> Result<(), IndexError> {
    let writing: Vec<&str> = names
        .iter()
        .filter_map(|name| indices.get(name))
        .filter(|meta| written_through(indices, meta).is_some())
        .map(|meta| meta.name.as_str())
        .collect();
    if writing.is_empty() {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "cannot close the following data stream write indices [{}]",
        writing.join(", ")
    )))
}

/// How a write treats the document's present state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Index {
        /// With `if_seq_no` and `if_primary_term`.
        conditional: bool,
    },
    Create,
    /// An update or a delete.
    Change,
}

/// Checks a write that a client sent to `target` and that goes to the index `meta`: a stream only takes new documents,
/// and its backing indices only changes of the ones they have.
///
/// # Errors
///
/// `illegal_argument_exception` in OpenSearch's words.
pub fn check_write(meta: &IndexMeta, target: &str, op: Op) -> Result<(), IndexError> {
    let Some(stream) = meta.stream() else {
        return Ok(());
    };
    if target != stream && !meta.has_stream_alias(target) {
        return check_backing(stream, op);
    }
    if op == Op::Create {
        return Ok(());
    }
    Err(IndexError::illegal_argument(
        "only write ops with an op_type of create are allowed in data streams",
    ))
}

/// Checks a write to a backing index of `stream` by its own name.
///
/// # Errors
///
/// `illegal_argument_exception` in OpenSearch's words.
pub(crate) fn check_backing(stream: &str, op: Op) -> Result<(), IndexError> {
    let what = match op {
        Op::Index { conditional: false } => {
            "op_type=index and no if_primary_term and if_seq_no set"
        }
        Op::Create => "op_type=create",
        Op::Index { conditional: true } | Op::Change => return Ok(()),
    };
    Err(IndexError::illegal_argument(format!(
        "index request with {what} targeting backing indices is disallowed, target corresponding data stream \
         [{stream}] instead"
    )))
}

/// OpenSearch's odd answer to a read of one document through the stream `name`: its indices were left out.
#[must_use]
pub(crate) fn no_single_reads(name: &str) -> IndexError {
    IndexError::of(
        ErrorKind::IndexNotFoundException,
        "no such index [null]".to_owned(),
    )
    .with_metadata("resource.id", name)
    .with_metadata("resource.type", ResourceType::IndexExpression.as_str())
    .with_metadata("excluded_ds", "true")
}

/// The mappings a backing index gets under those of its template: the timestamp field, a `date`.
#[must_use]
pub fn timestamp_mapping(field: &str) -> Value {
    let mut parts = field.rsplit('.');
    let leaf = json!({ parts.next().unwrap_or_default(): {"type": "date"} });
    parts.fold(
        json!({ "properties": leaf }),
        |inner, part| json!({ "properties": { part: inner } }),
    )
}

/// Checks that `document` has one value in the timestamp field, and that the field is a `date`.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception`.
pub(crate) fn check_timestamp(
    field: &str,
    mappings: &Mappings,
    document: &serde_json::Map<String, Value>,
) -> Result<(), IndexError> {
    let is_date = matches!(
        fields::lookup(mappings, field),
        Some(FieldType::Date(_) | FieldType::DateNanos(_))
    );
    if is_date && count(document, field) == 1 {
        return Ok(());
    }
    Err(
        IndexError::mapper_parsing("failed to parse").with_caused_by(IndexError::illegal_argument(
            format!(
                "documents must contain a single-valued timestamp field '{field}' of date type"
            ),
        )),
    )
}

/// How many values `document` has at the dotted `path`.
fn count(document: &serde_json::Map<String, Value>, path: &str) -> usize {
    fn values(value: &Value) -> usize {
        match value {
            Value::Null => 0,
            Value::Array(items) => items.iter().map(values).sum(),
            _ => 1,
        }
    }
    fn under(value: &Value, path: &str) -> usize {
        match value {
            Value::Object(object) => count(object, path),
            Value::Array(items) => items.iter().map(|item| under(item, path)).sum(),
            _ => 0,
        }
    }
    let here = document.get(path).map_or(0, values);
    let deeper: usize = path
        .match_indices('.')
        .filter_map(|(at, _)| Some(under(document.get(&path[..at])?, &path[at + 1..])))
        .sum();
    here + deeper
}

#[cfg(test)]
mod tests;
