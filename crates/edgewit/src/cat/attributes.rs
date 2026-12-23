//! `GET /_cat/nodeattrs` and `GET /_cat/fielddata[/{fields}]`.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-nodeattrs/>
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-field-data/>

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::Member;

use super::{
    cluster::host_of,
    columns::{FIELDDATA, NODEATTRS},
};
use crate::{
    cluster::{Cluster, report::myself},
    node::Node,
};

type Params = Query<Vec<(String, String)>>;

/// Handles `GET /_cat/nodeattrs`: a row for each `node.attr.*` of each node.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/nodeattrs", responses((status = 200, description = "The nodes' own attributes.")))]
pub async fn nodeattrs(
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    const ALLOWED: [&str; 4] = [
        "local",
        "cluster_manager_timeout",
        "master_timeout",
        "timeout",
    ];
    if let Some(help) = NODEATTRS.check(&uri, &query, &ALLOWED)? {
        return Ok(help);
    }
    let members: Vec<Member> = match &cluster {
        Some(cluster) => cluster.state().live_members().cloned().collect(),
        None => vec![myself(&node)],
    };
    let rows: Vec<(&Member, &String, &String)> = members
        .iter()
        .flat_map(|member| {
            let attributes = member.attributes.iter();
            attributes.map(move |(name, value)| (member, name, value))
        })
        .collect();
    NODEATTRS.answer(&query, &rows, |row, column| {
        let (member, name, value) = row;
        let text = match column {
            "node" => member.name.clone(),
            "attr" => (*name).clone(),
            "value" => (*value).clone(),
            // Shortened, as OpenSearch does without `full_id`.
            "id" => member.id.chars().take(4).collect(),
            "port" => member.transport.rsplit(':').next()?.to_owned(),
            _ => host_of(&member.http),
        };
        Some(text.into())
    })
}

fn no_fielddata(uri: &Uri, query: &[(String, String)]) -> Result<Response, Response> {
    if let Some(help) = FIELDDATA.check(uri, query, &["bytes", "fields"])? {
        return Ok(help);
    }
    let none: [(); 0] = [];
    FIELDDATA.answer(query, &none, |(), _| None)
}

/// Handles `GET /_cat/fielddata`: no row, as Edgewit loads no field data; values are read from disk.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/fielddata", responses((status = 200, description = "No rows: Edgewit has no field data cache.")))]
pub async fn fielddata(uri: Uri, Query(query): Params) -> Result<Response, Response> {
    no_fielddata(&uri, &query)
}

/// Handles `GET /_cat/fielddata/{fields}`.
///
/// # Errors
///
/// As [`fielddata`].
#[utoipa::path(
    get,
    path = "/_cat/fielddata/{fields}",
    params(("fields" = String, Path, description = "A comma list of fields.")),
    responses((status = 200, description = "No rows: Edgewit has no field data cache."))
)]
pub async fn fielddata_of(uri: Uri, Query(query): Params) -> Result<Response, Response> {
    no_fielddata(&uri, &query)
}
