//! `GET /_cat/pit_segments` (ADR 0404): the segments that points in time hold, which stay on the disk until these are
//! freed.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-pit-segments/>

use std::collections::BTreeSet;

use axum::{
    Extension,
    body::Bytes,
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    error::IndexError,
    json_tree::{Kind, Node as Json},
    search::request,
    shard::maintenance::{Segment, segment_version},
};

use super::{cluster::host_of, columns::PIT_SEGMENTS, segments::of_segment, table::Cell};
use crate::{
    cluster::shards::pinned::{Pinned, PinnedCopy, gather},
    contexts,
    error::OpenSearchError,
    search::scroll::Holders,
    security::{Caller, PIT_SEGMENTS as ACTION, bodies::allow_on, restrictions::Reader},
};

type Params = Query<Vec<(String, String)>>;

/// Where points in time are named by their ids; those of every one need `_all` behind it.
pub(crate) const PATH: &str = "/_cat/pit_segments";

const ALL: &str = "_all";

/// A segment of a shard copy that a point in time holds, and its place among the copy's segments.
struct Row<'a> {
    copy: &'a PinnedCopy,
    primary: bool,
    ip: String,
    node: &'a str,
    at: usize,
    segment: &'a Segment,
}

/// Handles `GET /_cat/pit_segments/_all`: the segments that any point in time holds.
///
/// # Errors
///
/// 400 for an unrecognized parameter or column.
#[utoipa::path(
    get,
    path = "/_cat/pit_segments/_all",
    responses((status = 200, description = "Each segment of each shard of each open point in time."))
)]
pub async fn of_all(
    State(held): State<Holders>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    answer(held, &reader, &[ALL.to_owned()], &uri, &query).await
}

/// Handles `GET /_cat/pit_segments`: the segments that the points in time in the body's `pit_id` hold.
///
/// # Errors
///
/// 400 for an unrecognized parameter or column, a wrong body and one that names no point in time, 403 when the user may
/// see these neither in the cluster nor on their indices.
#[utoipa::path(
    get,
    path = "/_cat/pit_segments",
    responses((status = 200, description = "Each segment of each shard of the points in time in `pit_id`."))
)]
pub async fn of_some(
    State(held): State<Holders>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let ids = named(&body).map_err(OpenSearchError::from)?;
    let reader = Reader::new(caller.as_deref());
    answer(held, &reader, &ids, &uri, &query).await
}

/// The ids in a request's body.
fn named(body: &[u8]) -> Result<Vec<String>, IndexError> {
    let text = String::from_utf8_lossy(body);
    let Some(body) = request::first_value(&text)? else {
        return Ok(Vec::new());
    };
    let Some(fields) = body.fields() else {
        return Err(IndexError::illegal_argument(
            "Malformed content, must start with an object",
        ));
    };
    let mut ids = Vec::new();
    for field in fields {
        if field.name != "pit_id" {
            return Err(IndexError::illegal_argument(format!(
                "Unknown parameter [{}] in request body or parameter is of the wrong type[{}] ",
                field.name,
                field.value.token()
            )));
        }
        let (place, values) = match &field.value.kind {
            Kind::Array(values) => ("pit_id array element", values.as_slice()),
            _ => ("pit_id element", std::slice::from_ref(&field.value)),
        };
        for value in values {
            ids.push(id_of(value).ok_or_else(|| {
                let refused = format!("{place} should only contain PIT identifier");
                IndexError::illegal_argument(refused)
            })?);
        }
    }
    Ok(ids)
}

fn id_of(value: &Json) -> Option<String> {
    match &value.kind {
        Kind::String(text) => Some(text.clone()),
        Kind::Number(number) => Some(number.to_string()),
        Kind::Bool(flag) => Some(flag.to_string()),
        Kind::Null | Kind::Array(_) | Kind::Object(_) => None,
    }
}

async fn answer(
    held: Holders,
    reader: &Reader,
    ids: &[String],
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    if let Some(help) = PIT_SEGMENTS.check(uri, query, &["bytes"])? {
        return Ok(help);
    }
    if ids.is_empty() {
        let refused = IndexError::validation("no pit ids specified");
        return Err(OpenSearchError::from(refused).into());
    }
    let every = matches!(ids, [id] if id == ALL);
    if !every {
        for id in ids {
            contexts::pit_id(id).map_err(OpenSearchError::from)?;
        }
    }
    let own = held.node.id.clone();
    let pinned = gather(held.cluster.as_deref(), held.contexts, own).await?;
    let copies = copies_of(&pinned, |id| every || ids.iter().any(|named| named == id));
    let catalog = held.engine.catalog();
    if let Some(subject) = reader.subject()
        && !subject.privileges.allows_cluster(ACTION)
    {
        let indices: BTreeSet<&str> = copies.iter().map(|(_, copy)| copy.index.as_str()).collect();
        allow_on(catalog, subject, ACTION, indices).map_err(OpenSearchError::from)?;
    }
    let state = held.cluster.map(|cluster| cluster.state());
    let mut rows = Vec::new();
    for (node, copy) in copies {
        // A closed or deleted index has no point in time in OpenSearch.
        let open = catalog
            .get(&copy.index)
            .is_some_and(|meta| meta.uuid == copy.uuid && !meta.closed);
        if !open {
            continue;
        }
        let (primary, ip) = match &state {
            None => (true, held.node.publish_address().ip().to_string()),
            Some(state) => {
                let copies = state.copies(&copy.uuid, copy.shard);
                let member = state.members.get(node);
                (
                    copies.is_some_and(|copies| copies.primary.as_deref() == Some(node)),
                    member.map_or_else(String::new, |member| host_of(&member.transport)),
                )
            }
        };
        rows.extend(copy.segments.iter().enumerate().map(|(at, segment)| Row {
            copy,
            primary,
            ip: ip.clone(),
            node,
            at,
            segment,
        }));
    }
    let version = segment_version();
    PIT_SEGMENTS.answer(query, &rows, |row, column| {
        Some(match column {
            "index" => row.copy.index.as_str().into(),
            "shard" => Cell::Number(row.copy.shard.into()),
            "prirep" => if row.primary { "p" } else { "r" }.into(),
            "ip" => row.ip.as_str().into(),
            "id" => row.node.into(),
            _ => of_segment((row.at, row.segment), &version, column),
        })
    })
}

/// The shard copies of the points in time that are `asked` for, each with its node, by index and shard and then as the
/// points in time were opened.
fn copies_of(pinned: &[Pinned], asked: impl Fn(&str) -> bool) -> Vec<(&str, &PinnedCopy)> {
    let points = pinned
        .iter()
        .filter(|point| point.pit.as_deref().is_some_and(&asked));
    let mut copies: Vec<(&str, &PinnedCopy)> = points
        .flat_map(|point| {
            let parts = point.parts.iter().filter_map(|(node, number)| {
                pinned
                    .iter()
                    .find(|part| part.node == *node && part.number == *number)
            });
            std::iter::once(point).chain(parts)
        })
        .flat_map(|part| part.copies.iter().map(|copy| (part.node.as_str(), copy)))
        .collect();
    copies.sort_by_key(|(_, copy)| (&copy.index, copy.shard));
    copies
}

#[cfg(test)]
mod tests;
