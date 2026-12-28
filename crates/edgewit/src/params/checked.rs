//! The values of parameters that change nothing in Edgewit, or that a route reads late, checked as OpenSearch does
//! (ADR 0443): a typo is told and not passed over.

use axum::{
    Router,
    extract::Request,
    http::{Method, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::{error::IndexError, units};

use super::{boolean, last, long, pairs, time_value};
use crate::{active_shards, error::OpenSearchError, index_options, tasks};

/// What a value has to be.
#[derive(Debug, Clone, Copy)]
enum Is {
    /// `true` or `false`.
    Flag,
    /// An option for indices, which has an error of its own.
    Option,
    Long,
    /// The id of a task, or nothing.
    Task,
    /// Nodes, beside no task's id.
    NoNodes,
    /// A list of whole numbers.
    Numbers,
    /// The copies of a shard to wait for.
    Copies,
    /// The parts that a request by query runs in.
    Slices,
    Time,
    /// A time that OpenSearch names after its request.
    TimeOf(&'static str),
    OneOf(&'static [&'static str]),
}

type Check = (&'static str, Is);

/// Routes and their checks. `*` stands for a part of a path that is a name of the user's, `?` for any, `**` at its end for the rest of it, `|` between two that
/// have the same checks.
const CHECKS: &[(&[Method], &str, &[Check])] = &[
    (READ, "_cat/allocation/**", &[("timeout", NODES_STATS)]),
    (
        READ,
        "_cat/nodeattrs|_cat/nodes|_cat/plugins|_cat/thread_pool/**",
        &[("timeout", NODES_INFO)],
    ),
    (
        READ,
        "_cat/recovery/**",
        &[
            ("detailed", Is::Flag),
            ("timeout", Is::TimeOf("RecoveryRequest.timeout")),
        ],
    ),
    (
        READ,
        "_cat/segment_replication/**",
        &[
            ("shards", Is::Numbers),
            (
                "timeout",
                Is::TimeOf("SegmentReplicationStatsRequest.timeout"),
            ),
        ],
    ),
    (
        READ,
        "_cat/snapshots/**",
        &[("ignore_unavailable", Is::Flag)],
    ),
    (
        READ,
        "_component_template/**|_index_template/**|_template/**",
        &[
            ("flat_settings", Is::Flag),
            ("local", Is::Flag),
            ("pretty", Is::Flag),
        ],
    ),
    (
        READ,
        "_alias/**|_aliases/**|*/_alias/**|*/_aliases/**",
        &[("local", Is::Flag), ("pretty", Is::Flag)],
    ),
    (
        READ,
        "*",
        &[("flat_settings", Is::Flag), ("include_defaults", Is::Flag)],
    ),
    (
        READ,
        "_cluster/state/**",
        &[
            ("allow_no_indices", Is::Option),
            ("ignore_unavailable", Is::Option),
            ("flat_settings", Is::Flag),
            ("local", Is::Flag),
            ("pretty", Is::Flag),
            ("wait_for_metadata_version", Is::Long),
            ("wait_for_timeout", Is::Time),
        ],
    ),
    (READ, "_nodes/**", &[("pretty", Is::Flag)]),
    (
        READ,
        "_nodes/stats/**|_nodes/?/stats/**",
        &[
            ("include_segment_file_sizes", Is::Flag),
            ("timeout", NODES_STATS),
        ],
    ),
    (
        READ,
        "_stats/**|*/_stats/**",
        &[
            ("forbid_closed_indices", Is::Flag),
            ("include_segment_file_sizes", Is::Flag),
            ("include_unloaded_segments", Is::Flag),
            ("level", Is::OneOf(&["cluster", "indices", "shards"])),
        ],
    ),
    (
        READ,
        "_snapshot/**",
        &[("local", Is::Flag), ("verbose", Is::Flag)],
    ),
    (
        ANY,
        "_search/template|*/_search/template",
        &[("explain", Is::Flag), ("timeout", Is::Time)],
    ),
    (
        WRITE,
        "_cache/clear|*/_cache/clear",
        &[
            ("fielddata", Is::Flag),
            ("file", Is::Flag),
            ("query", Is::Flag),
            ("request", Is::Flag),
        ],
    ),
    (
        ANY,
        "_flush|*/_flush",
        &[("force", Is::Flag), ("wait_if_ongoing", Is::Flag)],
    ),
    (
        WRITE,
        "_forcemerge|*/_forcemerge",
        &[
            ("flush", Is::Flag),
            ("only_expunge_deletes", Is::Flag),
            ("primary_only", Is::Flag),
            ("wait_for_completion", Is::Flag),
        ],
    ),
    (
        WRITE,
        "_reindex|*/_delete_by_query|*/_update_by_query",
        &[
            ("scroll", Is::Time),
            ("slices", Is::Slices),
            ("timeout", Is::Time),
            ("wait_for_active_shards", Is::Copies),
        ],
    ),
    (
        WRITE,
        "_open|_close|*/_open|*/_close",
        &[
            ("timeout", Is::Time),
            ("wait_for_active_shards", Is::Copies),
        ],
    ),
    (
        WRITE,
        "_cluster/reroute|_aliases|*/_block/*|*",
        &[("timeout", Is::Time)],
    ),
    (
        WRITE,
        "*/_alias|*/_alias/*|*/_aliases|*/_aliases/*",
        &[("timeout", Is::Time)],
    ),
    (WRITE, "_ingest/pipeline/*", &[("timeout", Is::Time)]),
    (
        WRITE,
        "_snapshot/*",
        &[("timeout", Is::Time), ("verify", Is::Flag)],
    ),
    (
        WRITE,
        "_snapshot/*/_verify|_snapshot/*/_cleanup",
        &[("timeout", Is::Time)],
    ),
    (WRITE, "_tasks/_cancel", &[("parent_task_id", Is::Task)]),
    (
        WRITE,
        "_tasks/*/_cancel",
        &[("parent_task_id", Is::Task), ("nodes", Is::NoNodes)],
    ),
];

const READ: &[Method] = &[Method::GET, Method::HEAD];
const WRITE: &[Method] = &[Method::POST, Method::PUT, Method::DELETE];
const ANY: &[Method] = &[Method::GET, Method::POST];
const NODES_INFO: Is = Is::TimeOf("NodesInfoRequest.timeout");
const NODES_STATS: Is = Is::TimeOf("NodesStatsRequest.timeout");

/// `router` with the values of each request checked.
pub fn layer<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
    router.layer(middleware::from_fn(read))
}

async fn read(request: Request, next: Next) -> Response {
    match check(request.method(), request.uri()) {
        Ok(()) => next.run(request).await,
        Err(refused) => refused.into_response(),
    }
}

/// Checks each value in `uri` that a row of [`CHECKS`] names.
fn check(method: &Method, uri: &Uri) -> Result<(), OpenSearchError> {
    if uri.query().is_none() {
        return Ok(());
    }
    let query = pairs(uri);
    let path: Vec<&str> = uri.path().trim_matches('/').split('/').collect();
    let rows = CHECKS.iter().filter(|(methods, patterns, _)| {
        methods.contains(method) && patterns.split('|').any(|pattern| fits(pattern, &path))
    });
    for (name, is) in rows.flat_map(|(_, _, checks)| *checks) {
        if let Some(value) = last(&query, name) {
            is.met(&query, name, value)?;
        }
    }
    Ok(())
}

/// Whether the parts of `path` are those of `pattern`.
fn fits(pattern: &str, path: &[&str]) -> bool {
    let (pattern, open) = match pattern.strip_suffix("/**") {
        Some(pattern) => (pattern, true),
        None => (pattern, false),
    };
    let parts = pattern.split('/').count();
    (path.len() == parts || open && path.len() > parts)
        && pattern
            .split('/')
            .zip(path)
            .all(|(part, given)| match part {
                "?" => true,
                // The name of an index, which is no name of a route.
                "*" => *given == "_all" || !given.starts_with('_') && !given.is_empty(),
                _ => part == *given,
            })
}

impl Is {
    /// Refuses `value`, the last `name` of `query`, when it is something else.
    fn met(
        self,
        query: &[(String, String)],
        name: &str,
        value: &str,
    ) -> Result<(), OpenSearchError> {
        match self {
            Self::Flag => boolean(query, name).map(drop),
            Self::Option => index_options::flag(query, name).map(drop),
            Self::Task | Self::NoNodes if value.is_empty() => Ok(()),
            Self::Task => tasks::api::parse(value).map(drop),
            Self::NoNodes => {
                let mistake = "task id cannot be used together with node ids";
                Err(IndexError::validation(mistake).into())
            }
            Self::Long => long(query, name).map(drop),
            Self::Numbers => numbers(value),
            Self::Copies => active_shards::copies(value).map(drop),
            Self::Slices => slices(value),
            Self::Time => time_value(query, name),
            Self::TimeOf(shown) => Ok(units::time_value(shown, value).map(drop)?),
            Self::OneOf(names) if names.contains(&value.to_lowercase().as_str()) => Ok(()),
            Self::OneOf(names) => Err(OpenSearchError::illegal_argument(format!(
                "{name} parameter must be one of [{}] but was [{value}]",
                names.join("] or [")
            ))),
        }
    }
}

/// Refuses a list with something that is no whole number.
fn numbers(list: &str) -> Result<(), OpenSearchError> {
    let wrong = list
        .split(',')
        .find(|number| !number.is_empty() && number.parse::<i32>().is_err());
    wrong.map_or(Ok(()), |number| {
        Err(IndexError::number_format(number).into())
    })
}

/// Refuses parts that are neither `auto` nor a number above zero.
fn slices(value: &str) -> Result<(), OpenSearchError> {
    let refused = || {
        IndexError::illegal_argument(format!(
            "[slices] must be a positive integer or the string \"auto\", but was [{value}]"
        ))
    };
    match value.parse::<i32>() {
        _ if value == "auto" => Ok(()),
        Ok(1..) => Ok(()),
        Ok(_) => Err(refused().into()),
        Err(_) => Err(refused()
            .with_caused_by(IndexError::number_format(value))
            .into()),
    }
}

#[cfg(test)]
mod tests;
