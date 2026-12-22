//! Index templates that make data streams (ADR 0130): `"data_stream": {}`, with the timestamp field, `@timestamp`
//! unless `timestamp_field.name` says otherwise.
//! <https://docs.opensearch.org/3.10/im-plugin/data-streams/>

use std::collections::{BTreeMap, BTreeSet};

use super::{IndexTemplate, best, body::deep_merge};
use crate::{
    data_stream::{TIMESTAMP, timestamp_mapping},
    error::IndexError,
    json_tree::{Kind, Node, Pos},
};

/// Parses the `data_stream` of a template: its timestamp field. OpenSearch ignores the keys it does not know, such as
/// Elasticsearch's `hidden`, and so does this.
pub(super) fn parse(node: &Node) -> Result<String, IndexError> {
    let Kind::Object(fields) = &node.kind else {
        return Err(wrong_type(node, "index_template", "data_stream"));
    };
    let Some(field) = fields.iter().find(|field| field.name == "timestamp_field") else {
        return Ok(TIMESTAMP.to_owned());
    };
    timestamp_field(&field.value).map_err(|refused| {
        let (at, cause) = *refused;
        let failed = |parser: &str, field: &str, cause: IndexError| {
            IndexError::x_content(
                at,
                parser,
                &format!("failed to parse field [{field}]"),
                Some(cause),
            )
        };
        let inner = failed("data_stream_template", "timestamp_field", cause);
        failed("index_template", "data_stream", inner)
    })
}

/// The `name` in `timestamp_field`, or where reading it failed and why.
fn timestamp_field(node: &Node) -> Result<String, Box<(Pos, IndexError)>> {
    let refuse = |node: &Node, parser: &str, field: &str| {
        Box::new((node.pos, wrong_type(node, parser, field)))
    };
    let Kind::Object(fields) = &node.kind else {
        return Err(refuse(node, "data_stream_template", "timestamp_field"));
    };
    let name = fields
        .iter()
        .find(|field| field.name == "name")
        .ok_or_else(|| Box::new((node.end, IndexError::illegal_argument("Required [name]"))))?;
    name.value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| refuse(&name.value, "timestamp_field", "name"))
}

fn wrong_type(node: &Node, parser: &str, field: &str) -> IndexError {
    IndexError::x_content(
        node.pos,
        parser,
        &format!("{field} doesn't support values of type: {}", node.token()),
        None,
    )
}

impl IndexTemplate {
    /// This template over the mapping of the timestamp field `field`, a `date` unless the template says otherwise.
    pub(crate) fn over_timestamp(&self, field: &str) -> Self {
        let mut mappings = timestamp_mapping(field);
        if let Some(own) = &self.mappings {
            deep_merge(&mut mappings, own);
        }
        Self {
            mappings: Some(mappings),
            ..self.clone()
        }
    }

    /// How OpenSearch starts the refusal of this template, as `name`, when data streams would lose theirs to it.
    pub(super) fn leaves_streams(&self, name: &str) -> String {
        format!(
            "composable template [{name}] with index patterns [{}], priority [{}]{}",
            self.index_patterns.join(", "),
            self.priority
                .map_or_else(|| "null".to_owned(), |priority| priority.to_string()),
            if self.data_stream.is_none() {
                " and no data stream configuration"
            } else {
                ""
            }
        )
    }
}

/// Checks that each of `streams` still matches a template in `map` that makes data streams.
///
/// # Errors
///
/// `illegal_argument_exception`: `refused`, and the streams.
pub(super) fn check_streams(
    map: &BTreeMap<String, IndexTemplate>,
    streams: &BTreeSet<String>,
    refused: &str,
) -> Result<(), IndexError> {
    let orphans: Vec<&str> = streams
        .iter()
        .filter(|stream| {
            best(map, stream, false).is_none_or(|(_, template)| template.data_stream.is_none())
        })
        .map(String::as_str)
        .collect();
    if orphans.is_empty() {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "{refused} would cause data streams [{}] to no longer match a data stream template",
        orphans.join(", ")
    )))
}

/// Checks that none of `streams` uses the template `name`.
///
/// # Errors
///
/// `illegal_argument_exception` naming those that do.
pub(super) fn check_unused(
    map: &BTreeMap<String, IndexTemplate>,
    streams: &BTreeSet<String>,
    name: &str,
) -> Result<(), IndexError> {
    let using: Vec<&str> = streams
        .iter()
        .filter(|stream| best(map, stream, false).is_some_and(|(used, _)| used == name))
        .map(String::as_str)
        .collect();
    if using.is_empty() {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "unable to remove composable templates [{name}] as they are in use by a data streams [{}]",
        using.join(", ")
    )))
}
