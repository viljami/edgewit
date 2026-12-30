//! Index aliases (T-147): a name that points to one or more indices, with an optional filter, routing and write index. Aliases
//! live on their indices in the catalog, so a change commits with them (ADR 0005).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/alias/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/update-alias/>

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use self::actions::{Action, parse_actions};

pub mod actions;
pub mod asked;
pub mod entry;
pub mod named;
pub mod put;
pub mod routing;

use crate::{
    catalog::{Added, IndexMeta, added, glob_matches, shows_hidden},
    data_stream,
    error::{ErrorKind, IndexError},
    json_tree, mapping,
    search::{
        query::{self, Bool, Query},
        template_query,
    },
};

/// An alias as one index has it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alias {
    /// A query: searches through the alias see only the documents it matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
    /// `Some(true)`: writes through the alias go to this index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_write_index: Option<bool>,
    /// `Some(true)`: a wildcard passes over the alias unless it asks for hidden names (ADR 0366).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_hidden: Option<bool>,
    /// The routing of every document written or read through the alias (ADR 0097).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_routing: Option<String>,
    /// The routing values, comma-separated, whose shards a search through the alias reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_routing: Option<String>,
}

/// The keys of an alias body, which an `add` action may have too.
pub(crate) const KEYS: [&str; 6] = [
    "filter",
    "is_write_index",
    "routing",
    "index_routing",
    "search_routing",
    "is_hidden",
];

impl Alias {
    /// Parses an alias body (`{}`, `{"filter": …, "is_write_index": …}`) as the create body and `PUT /{index}/_alias`
    /// give it.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for an unknown key, a filter that is not a query, or several index routing values.
    pub fn parse(name: &str, body: &Value) -> Result<Self, IndexError> {
        let Value::Object(fields) = body else {
            return Err(IndexError::illegal_argument(format!(
                "failed to parse alias [{name}]"
            )));
        };
        let mut alias = Self::default();
        for (key, value) in fields {
            alias.set(name, key, value)?;
        }
        Ok(alias)
    }

    /// The alias that an `add` action with these `settings` gives each of `names`.
    pub(crate) fn of(names: &[String], settings: &[(String, Value)]) -> Result<Self, IndexError> {
        let mut alias = Self::default();
        for (key, value) in settings {
            alias.set(&names.join(","), key, value)?;
        }
        Ok(alias)
    }

    /// Sets one key of an alias body or an `add` action.
    pub(crate) fn set(&mut self, name: &str, key: &str, value: &Value) -> Result<(), IndexError> {
        match key {
            "filter" => self.filter = Some(check_filter(name, value)?),
            "is_write_index" => self.is_write_index = flag(value)?,
            "is_hidden" => self.is_hidden = flag(value)?,
            "routing" | "index_routing" | "search_routing" => self.set_routing(name, key, value)?,
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "unknown field [{key}]"
                )));
            }
        }
        Ok(())
    }

    /// The alias as `GET /{index}` and `GET /_alias` show it.
    #[must_use]
    pub fn render(&self) -> Value {
        let mut out = Map::new();
        if let Some(filter) = &self.filter {
            out.insert("filter".into(), filter.clone());
        }
        for (key, routing) in [
            ("index_routing", &self.index_routing),
            ("search_routing", &self.search_routing),
        ] {
            if let Some(routing) = routing {
                out.insert(key.into(), routing.as_str().into());
            }
        }
        for (key, flag) in [
            ("is_write_index", self.is_write_index),
            ("is_hidden", self.is_hidden),
        ] {
            if let Some(flag) = flag {
                out.insert(key.into(), flag.into());
            }
        }
        Value::Object(out)
    }

    /// Whether the wildcard `pattern` reaches the alias by its name, `name`: a hidden one as it does a hidden index.
    #[must_use]
    pub fn shown_to(&self, name: &str, pattern: &str) -> bool {
        glob_matches(pattern, name) && (self.is_hidden != Some(true) || shows_hidden(pattern, name))
    }

    /// The filter as a query. One that an earlier version took and this one refuses matches nothing: the alias must not
    /// show the documents that it was to leave out.
    #[must_use]
    pub fn query(&self) -> Option<Query> {
        let filter = self.filter.as_ref()?;
        Some(parse_query(filter).unwrap_or(Query::MatchNone))
    }
}

/// A flag of an alias body; none for `null`.
fn flag(value: &Value) -> Result<Option<bool>, IndexError> {
    match value {
        Value::Null => Ok(None),
        value => mapping::routing::flag(value).map(Some),
    }
}

/// The aliases of a create body, keyed by name.
///
/// # Errors
///
/// `invalid_alias_name_exception` for a bad name, and those of [`Alias::parse`].
pub fn parse_map(body: &Value) -> Result<BTreeMap<String, Alias>, IndexError> {
    let Value::Object(fields) = body else {
        return Err(IndexError::parse("failed to parse aliases"));
    };
    fields
        .iter()
        .map(|(name, value)| {
            validate_name(name)?;
            Ok((name.clone(), Alias::parse(name, value)?))
        })
        .collect()
}

/// OpenSearch's rules for an alias name (`AliasValidator`): no `_`, `-` or `+` first, none of the characters index
/// names refuse, not `.` or `..`. Upper case is allowed.
///
/// # Errors
///
/// `invalid_alias_name_exception` naming the rule.
pub fn validate_name(name: &str) -> Result<(), IndexError> {
    const INVALID: [char; 10] = [' ', '"', '*', '\\', '<', '|', ',', '>', '/', '?'];
    let why = if name.is_empty() {
        ": alias name must not be empty"
    } else if name.contains(INVALID) {
        r#": must not contain the following characters [ , ", *, \, <, |, ,, >, /, ?]"#
    } else if name.contains('#') {
        ": must not contain '#'"
    } else if name.contains(':') {
        ": must not contain ':'"
    } else if name.starts_with(['_', '-', '+']) {
        ": must not start with '_', '-', or '+'"
    } else if name == "." || name == ".." {
        ": must not be '.' or '..'"
    } else {
        return Ok(());
    };
    Err(IndexError::invalid_alias(name, why))
}

/// Checks that `filter` is a query Edgewit parses.
pub(crate) fn check_filter(name: &str, filter: &Value) -> Result<Value, IndexError> {
    parse_query(filter).map_err(|why| {
        IndexError::illegal_argument(format!("failed to parse filter for alias [{name}]"))
            .with_caused_by(why)
    })?;
    Ok(filter.clone())
}

fn parse_query(filter: &Value) -> Result<Query, IndexError> {
    if template_query::is_part_of(filter) {
        return Err(template_query::too_late());
    }
    let node = json_tree::parse(&filter.to_string()).map_err(IndexError::parse)?;
    query::parse(&node)
}

/// The indices that have alias `name`, sorted.
#[must_use]
pub fn members<'a>(indices: &'a BTreeMap<String, IndexMeta>, name: &str) -> Vec<&'a IndexMeta> {
    indices
        .values()
        .filter(|meta| meta.aliases.contains_key(name))
        .collect()
}

/// Whether `name` is an alias of some index.
#[must_use]
pub fn exists(indices: &BTreeMap<String, IndexMeta>, name: &str) -> bool {
    indices.values().any(|meta| meta.aliases.contains_key(name))
}

/// Every alias name, sorted.
#[must_use]
pub fn names(indices: &BTreeMap<String, IndexMeta>) -> BTreeSet<String> {
    indices
        .values()
        .flat_map(|meta| meta.aliases.keys().cloned())
        .collect()
}

/// The index that writes through `name` go to: `name` itself when it is an index; for an alias, its write index, or
/// its only index unless that one has `is_write_index: false`; for a data stream, its newest backing index.
///
/// # Errors
///
/// `index_not_found_exception` (as document APIs report it) when `name` is neither, or OpenSearch's
/// `illegal_argument_exception` when the alias has no write index.
pub fn write_index(
    indices: &BTreeMap<String, IndexMeta>,
    name: &str,
) -> Result<String, IndexError> {
    if indices.contains_key(name) {
        return Ok(name.to_owned());
    }
    if let Some(meta) = data_stream::write_index(indices, name) {
        return Ok(meta.name.clone());
    }
    let members = members(indices, name);
    if members.is_empty() {
        return Err(IndexError::not_found(name).for_documents());
    }
    let flagged = |meta: &&IndexMeta| meta.aliases[name].is_write_index;
    if let Some(meta) = members.iter().find(|meta| flagged(meta) == Some(true)) {
        let stream = meta.stream().filter(|_| meta.has_stream_alias(name));
        let newest = stream.and_then(|stream| data_stream::write_index(indices, stream));
        return Ok(newest.unwrap_or(meta).name.clone());
    }
    match members.as_slice() {
        [only] if flagged(only) != Some(false) && !only.has_stream_alias(name) => {
            Ok(only.name.clone())
        }
        _ => Err(IndexError::illegal_argument(format!(
            "no write index is defined for alias [{name}]. The write index may be explicitly disabled using \
             is_write_index=false or the alias points to multiple indices without one being designated as a write \
             index"
        ))),
    }
}

/// The one index a single-document read through `name` goes to.
///
/// # Errors
///
/// `index_not_found_exception` (as document APIs report it), or OpenSearch's `illegal_argument_exception` when the
/// alias has more than one index. A data stream has none, as OpenSearch reads single documents by the backing index.
pub fn single_index(
    indices: &BTreeMap<String, IndexMeta>,
    name: &str,
) -> Result<String, IndexError> {
    if indices.contains_key(name) {
        return Ok(name.to_owned());
    }
    match members(indices, name).as_slice() {
        [] if data_stream::exists(indices, name) => Err(data_stream::no_single_reads(name)),
        [] => Err(IndexError::not_found(name).for_documents()),
        some if some.iter().any(|meta| meta.has_stream_alias(name)) => {
            Err(data_stream::no_single_reads(name))
        }
        [only] => Ok(only.name.clone()),
        many => Err(IndexError::illegal_argument(format!(
            "alias [{name}] has more than one index associated with it [{}], can't execute a single index op",
            many.iter()
                .map(|meta| meta.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// Checks the aliases of `indices` after a change: no alias named like an index, and at most one write index per
/// alias, and no index or alias named like a data stream.
///
/// # Errors
///
/// `invalid_alias_name_exception` or `illegal_state_exception`.
pub fn check(indices: &BTreeMap<String, IndexMeta>) -> Result<(), IndexError> {
    data_stream::check_names(indices)?;
    for name in names(indices) {
        if let Some(index) = indices.get(&name) {
            return Err(IndexError {
                index: Some(index.name.clone()),
                index_uuid: Some(index.uuid.clone()),
                ..IndexError::invalid_alias(
                    &name,
                    ", an index exists with the same name as the alias",
                )
            });
        }
        // The backing indices of a stream that has the alias count as one.
        let writers: BTreeSet<&str> = members(indices, &name)
            .into_iter()
            .filter(|meta| meta.aliases[&name].is_write_index == Some(true))
            .map(|meta| match meta.stream() {
                Some(stream) if meta.has_stream_alias(&name) => stream,
                _ => meta.name.as_str(),
            })
            .collect();
        if writers.len() > 1 {
            return Err(IndexError::of(
                ErrorKind::IllegalStateException,
                format!(
                    "alias [{name}] has more than one write index [{}]",
                    writers.into_iter().collect::<Vec<_>>().join(",")
                ),
            ));
        }
        check_hidden(&name, &members(indices, &name))?;
    }
    Ok(())
}

/// Refuses an alias that is hidden on some of its indices, `members`, only.
fn check_hidden(name: &str, members: &[&IndexMeta]) -> Result<(), IndexError> {
    let (hidden, shown): (Vec<_>, Vec<_>) = members
        .iter()
        .partition(|meta| meta.aliases[name].is_hidden == Some(true));
    if hidden.is_empty() || shown.is_empty() {
        return Ok(());
    }
    let named = |metas: Vec<&&IndexMeta>| {
        let names: Vec<&str> = metas.iter().map(|meta| meta.name.as_str()).collect();
        names.join(",")
    };
    Err(IndexError::of(
        ErrorKind::IllegalStateException,
        format!(
            "alias [{name}] has is_hidden set to true on indices [{}] but does not have is_hidden set to true on \
             indices [{}]; alias must have the same is_hidden setting on all indices",
            named(hidden),
            named(shown)
        ),
    ))
}

/// For each index `expr` reaches only through aliases with filters, the query those filters make: a search through
/// them sees only what one of them matches. An index also reached by its name, a glob over index names or an alias
/// without a filter is not filtered.
#[must_use]
pub fn filters(indices: &BTreeMap<String, IndexMeta>, expr: &str) -> BTreeMap<String, Query> {
    let made = given_filters(indices, expr, Alias::query)
        .into_iter()
        .map(|(name, mut queries)| {
            let query = if queries.len() == 1 {
                queries.remove(0)
            } else {
                Query::Bool(Bool {
                    should: queries,
                    minimum_should_match: Some("1".to_owned()),
                    boost: 1.0,
                    ..Bool::default()
                })
            };
            (name, query)
        });
    made.collect()
}

/// What `read` makes of each filter of [`filters`], by index.
pub fn given_filters<T>(
    indices: &BTreeMap<String, IndexMeta>,
    expr: &str,
    read: impl Fn(&Alias) -> Option<T>,
) -> BTreeMap<String, Vec<T>> {
    let mut filters: BTreeMap<String, Vec<T>> = BTreeMap::new();
    let mut unfiltered = BTreeSet::new();
    for part in added(expr) {
        for meta in indices.values() {
            if names_index(meta, &part) {
                unfiltered.insert(meta.name.clone());
            }
            for (_, alias) in reached(meta, &part) {
                match read(alias) {
                    Some(filter) => filters.entry(meta.name.clone()).or_default().push(filter),
                    None => {
                        unfiltered.insert(meta.name.clone());
                    }
                }
            }
        }
    }
    filters.retain(|name, _| !unfiltered.contains(name));
    filters
}

/// Whether `part` of an expression reaches `meta` by its own name or its data stream's, not through an alias.
fn names_index(meta: &IndexMeta, part: &Added<'_>) -> bool {
    let text = part.text;
    let pattern = text == "_all" || text.contains('*');
    let streamed = meta
        .stream()
        .is_some_and(|name| name == text || pattern && glob_matches(text, name));
    (meta.name == text || streamed || pattern && meta.shown_to(text)) && part.keeps(meta)
}

/// The aliases of `meta` that `part` of an expression names.
fn reached<'a>(
    meta: &'a IndexMeta,
    part: &Added<'a>,
) -> impl Iterator<Item = (&'a String, &'a Alias)> {
    let text = part.text;
    meta.aliases.iter().filter(move |(name, alias)| {
        (*name == text || text.contains('*') && alias.shown_to(name, text)) && part.keeps_name(name)
    })
}

/// The index and the data stream of `meta` that have aliases of their own, with those.
///
/// A backing index without any is left out when its stream has some.
pub fn owners(meta: &IndexMeta) -> impl Iterator<Item = (&str, Vec<(&String, &Alias)>)> {
    let (streamed, own): (Vec<_>, Vec<_>) = meta
        .aliases
        .iter()
        .partition(|(name, _)| meta.has_stream_alias(name));
    let index = (!own.is_empty() || streamed.is_empty()).then_some((meta.name.as_str(), own));
    let stream = meta.stream().filter(|_| !streamed.is_empty());
    index
        .into_iter()
        .chain(stream.map(|stream| (stream, streamed)))
}

/// The `{"<index>": {"aliases": {…}}}` body of `GET /_alias`: for each of `metas`, and for the data streams of them that
/// have aliases, the aliases `wanted` keeps.
#[must_use]
pub fn render(metas: &[IndexMeta], wanted: impl Fn(&str) -> bool) -> Map<String, Value> {
    let owners = metas.iter().flat_map(owners);
    owners
        .map(|(owner, aliases)| {
            let aliases: Map<String, Value> = aliases
                .into_iter()
                .filter(|(name, _)| wanted(name))
                .map(|(name, alias)| (name.clone(), alias.render()))
                .collect();
            (owner.to_owned(), json!({ "aliases": aliases }))
        })
        .collect()
}

#[cfg(test)]
mod tests;
