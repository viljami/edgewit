//! `POST /{alias}/_rollover[/{new_index}]` (T-150): when the write index of the alias or data stream meets a condition,
//! a new index takes its place, created and switched in one catalog commit (ADR 0015, ADR 0130).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/rollover/>

use crate::settings::Level;
use serde_json::{Map, Value};

use crate::{
    alias::{self, Alias},
    catalog::IndexMeta,
    data_stream,
    engine::Engine,
    error::IndexError,
    json_tree::{self, Field, Kind},
    suggest, units,
};

/// One rollover condition as given, and its threshold.
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    MaxAge {
        text: String,
        ms: u64,
    },
    MaxDocs(u64),
    /// `max_size` or `max_primary_shard_size`.
    MaxSize {
        key: String,
        text: String,
        bytes: u64,
    },
}

impl Condition {
    /// OpenSearch's key for the condition in the response: `[max_docs: 1]`.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::MaxAge { text, .. } => format!("[max_age: {text}]"),
            Self::MaxDocs(docs) => format!("[max_docs: {docs}]"),
            Self::MaxSize { key, text, .. } => format!("[{key}: {text}]"),
        }
    }

    fn met(&self, stats: &Stats) -> bool {
        match self {
            Self::MaxAge { ms, .. } => stats.age_ms >= *ms,
            Self::MaxDocs(docs) => stats.docs >= *docs,
            Self::MaxSize { key, bytes, .. } if key == "max_size" => stats.bytes >= *bytes,
            Self::MaxSize { bytes, .. } => stats.largest_shard >= *bytes,
        }
    }
}

/// What the conditions are checked against.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub age_ms: u64,
    pub docs: u64,
    pub bytes: u64,
    /// Those of the largest primary shard.
    pub largest_shard: u64,
}

/// A rollover request's body: its conditions, and the create body (`settings`, `mappings`, `aliases`) for the new
/// index.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub conditions: Vec<Condition>,
    pub create_body: Map<String, Value>,
}

/// What a rollover did.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub old_index: String,
    pub new_index: String,
    pub rolled_over: bool,
    /// Each condition's label and whether it was met.
    pub conditions: Vec<(String, bool)>,
}

/// Parses a rollover body (empty: no conditions).
///
/// # Errors
///
/// `x_content_parse_exception` for an unknown key or a bad value, as OpenSearch reports it.
pub fn parse(body: &[u8]) -> Result<Request, IndexError> {
    let mut request = Request::default();
    let text = String::from_utf8_lossy(body);
    if text.trim().is_empty() {
        return Ok(request);
    }
    let node = json_tree::parse(&text).map_err(IndexError::parse)?;
    for field in node.fields().unwrap_or_default() {
        match field.name.as_str() {
            "conditions" => {
                let Kind::Object(conditions) = &field.value.kind else {
                    return Err(failed(field, "rollover", "conditions", None));
                };
                for condition in conditions {
                    request
                        .conditions
                        .push(parse_condition(condition).map_err(|cause| {
                            failed(condition, "rollover", "conditions", Some(cause))
                        })?);
                }
            }
            "settings" | "mappings" | "aliases" => {
                request
                    .create_body
                    .insert(field.name.clone(), field.value.to_value());
            }
            _ => {
                return Err(suggest::unknown_field("rollover", field));
            }
        }
    }
    Ok(request)
}

/// OpenSearch's `[line:col] [<parser>] failed to parse field [<name>]`, at the value being read.
fn failed(field: &Field, parser: &str, name: &str, cause: Option<IndexError>) -> IndexError {
    IndexError::x_content(
        field.value.pos,
        parser,
        &format!("failed to parse field [{name}]"),
        cause,
    )
}

fn parse_condition(field: &Field) -> Result<Condition, IndexError> {
    let text = match &field.value.kind {
        Kind::String(text) => text.clone(),
        Kind::Number(number) => number.to_string(),
        _ => String::new(),
    };
    let bad = |why: String| {
        failed(
            field,
            "conditions",
            &field.name,
            Some(IndexError::illegal_argument(why)),
        )
    };
    match field.name.as_str() {
        "max_age" => {
            let ms = units::given_ms(&text).ok_or_else(|| {
                bad(format!(
                    "failed to parse setting [max_age] with value [{text}] as a time value: unit is missing or \
                     unrecognized"
                ))
            })?;
            Ok(Condition::MaxAge { text, ms })
        }
        "max_docs" => text
            .parse()
            .map(Condition::MaxDocs)
            .map_err(|_| bad(format!("For input string: \"{text}\""))),
        "max_size" | "max_primary_shard_size" => {
            let bytes = units::bytes(&text).ok_or_else(|| {
                bad(format!(
                    "failed to parse setting [{}] with value [{text}] as a size in bytes: unit is missing or \
                     unrecognized",
                    field.name
                ))
            })?;
            Ok(Condition::MaxSize {
                key: field.name.clone(),
                text: text.to_lowercase(),
                bytes,
            })
        }
        name => {
            let hint = name
                .strip_prefix("min_")
                .map(|rest| format!(" did you mean [max_{rest}]?"))
                .unwrap_or_default();
            Err(IndexError::x_content(
                field.pos,
                "conditions",
                &format!("unknown field [{name}]{hint}"),
                None,
            ))
        }
    }
}

/// The name a rollover gives the next index: the old name's trailing number plus one, six digits at least.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when the old name does not end in `-<digits>`.
pub fn next_name(old: &str) -> Result<String, IndexError> {
    let invalid = || {
        IndexError::illegal_argument(format!(
            "index name [{old}] does not match pattern '^.*-\\d+$'"
        ))
    };
    let (stem, digits) = old.rsplit_once('-').ok_or_else(invalid)?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    let next = digits.parse::<u64>().map_err(|_| invalid())? + 1;
    Ok(format!("{stem}-{next:06}"))
}

/// Rolls `target` (an alias, or a data stream or its alias) over to `new_index` (or the next name) when no condition is given or one is met, as of
/// `now_ms`. With `dry_run`, checks and answers without changing anything.
///
/// # Errors
///
/// `illegal_argument_exception` when `target` is no alias or data stream or has no write index, the errors of [`next_name`],
/// of the new index's create body, `resource_already_exists_exception`, or `i_o_exception`.
pub fn run(
    engine: &Engine,
    target: &str,
    new_index: Option<&str>,
    request: &Request,
    dry_run: bool,
    now_ms: i64,
) -> Result<Outcome, IndexError> {
    let catalog = engine.catalog();
    if catalog.get(target).is_some() {
        return Err(IndexError::illegal_argument(
            "rollover target is a [concrete index] but one of [alias,data_stream] was expected",
        ));
    }
    let streamed = catalog.stream_written_as(target);
    let target = streamed.as_deref().unwrap_or(target);
    let stream = catalog.stream(target);
    if stream.is_some() {
        check_stream_request(new_index, request)?;
    } else if catalog
        .list()
        .iter()
        .all(|meta| !meta.aliases.contains_key(target))
    {
        return Err(IndexError::illegal_argument(format!(
            "rollover target [{target}] does not exist"
        )));
    }
    catalog.resolve_for(target, Level::MetadataWrite)?;
    let old_index = catalog.write_index(target)?;
    let new_index = match (new_index, &stream) {
        (Some(name), _) => name.to_owned(),
        (None, Some(stream)) => data_stream::backing_name(target, stream.generation() + 1),
        (None, None) => next_name(&old_index)?,
    };
    let stats = engine.stats_of(&old_index)?;
    let stats = Stats {
        age_ms: u64::try_from(now_ms)
            .unwrap_or(0)
            .saturating_sub(stats.created),
        docs: stats.docs(),
        bytes: stats.bytes(),
        largest_shard: stats.largest_shard().1,
    };
    let conditions: Vec<(String, bool)> = request
        .conditions
        .iter()
        .map(|condition| (condition.label(), condition.met(&stats)))
        .collect();
    let due = conditions.is_empty() || conditions.iter().any(|(_, met)| *met);
    let mut outcome = Outcome {
        old_index,
        new_index,
        rolled_over: false,
        conditions,
    };
    if dry_run || !due {
        return Ok(outcome);
    }
    crate::name::validate(&outcome.new_index)?;
    let new_meta = if let Some(stream) = &stream {
        let next = engine.next_backing(stream)?;
        catalog.extend_stream(&outcome.old_index, next.clone())?;
        next
    } else {
        let body = serde_json::to_vec(&request.create_body).map_err(std::io::Error::other)?;
        let new_meta = engine.new_index(&outcome.new_index, &body)?;
        switch(engine, target, &outcome.old_index, new_meta.clone())?;
        new_meta
    };
    if let Err(err) = engine.ism().on_created(&new_meta) {
        tracing::warn!(
            "index [{}]: no ISM policy attached: {}",
            new_meta.name,
            err.reason
        );
    }
    outcome.rolled_over = true;
    Ok(outcome)
}

/// Checks what a rollover of a data stream may ask for: its next backing index has a fixed name and is what its template
/// says.
fn check_stream_request(new_index: Option<&str>, request: &Request) -> Result<(), IndexError> {
    let given = |value: &Value| value.as_object().is_none_or(|object| !object.is_empty());
    let refusal = if new_index.is_some() {
        "new index name may not be specified when rolling over a data stream"
    } else if request.create_body.values().any(given) {
        "aliases, mappings, and index settings may not be specified when rolling over a data stream"
    } else {
        return Ok(());
    };
    Err(IndexError::illegal_argument(refusal))
}

/// Creates `new_meta` and makes it `alias`'s write index in one commit. An old write index marked
/// `is_write_index: true` stays in the alias as `false`; one that was the alias's only index without the flag leaves
/// it, as in OpenSearch.
fn switch(
    engine: &Engine,
    alias: &str,
    old: &str,
    mut new_meta: IndexMeta,
) -> Result<(), IndexError> {
    engine.catalog().transact(|indices| {
        if let Some(existing) = indices.get(&new_meta.name) {
            return Err(IndexError::already_exists_with_uuid(
                &existing.name,
                &existing.uuid,
            ));
        }
        if alias::exists(indices, &new_meta.name) {
            return Err(IndexError::invalid_new_name(
                &new_meta.name,
                "already exists as alias",
            ));
        }
        let old_meta = indices
            .get_mut(old)
            .ok_or_else(|| IndexError::not_found(old))?;
        let explicit = old_meta
            .aliases
            .get(alias)
            .and_then(|settings| settings.is_write_index)
            == Some(true);
        let settings = if explicit {
            let kept = old_meta.aliases.get_mut(alias).map(|kept| {
                kept.is_write_index = Some(false);
                kept.clone()
            });
            Alias {
                is_write_index: Some(true),
                ..kept.unwrap_or_default()
            }
        } else {
            old_meta.aliases.remove(alias).unwrap_or_default()
        };
        new_meta.aliases.insert(alias.to_owned(), settings);
        indices.insert(new_meta.name.clone(), new_meta);
        Ok(())
    })
}

#[cfg(test)]
mod tests;
