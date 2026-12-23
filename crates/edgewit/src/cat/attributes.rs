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

use super::{PARAMS, answer_of, cluster::host_of};
use crate::{
    cluster::{Cluster, report::myself},
    node::Node,
    params,
};

/// The columns shown without `h`, then those only `h` shows.
const COLUMNS: [&str; 7] = ["node", "host", "ip", "attr", "value", "id", "port"];
const SHOWN: usize = 5;

const FIELDDATA: [&str; 6] = ["id", "host", "ip", "node", "field", "size"];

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
    params::check(&uri, &query, &[PARAMS, &ALLOWED].concat())?;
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
    let columns = (&COLUMNS[..SHOWN], &COLUMNS[..]);
    answer_of(&query, "nodeattrs", columns, &rows, |row, column| {
        let (member, name, value) = row;
        Some(match column {
            "node" => member.name.clone(),
            "attr" => (*name).clone(),
            "value" => (*value).clone(),
            // Shortened, as OpenSearch does without `full_id`.
            "id" => member.id.chars().take(4).collect(),
            "port" => member.transport.rsplit(':').next()?.to_owned(),
            _ => host_of(&member.http),
        })
    })
}

fn no_fielddata(uri: &Uri, query: &[(String, String)]) -> Result<Response, Response> {
    params::check(uri, query, &[PARAMS, &["bytes", "fields"]].concat())?;
    let none: [(); 0] = [];
    answer_of(
        query,
        "fielddata",
        (&FIELDDATA, &FIELDDATA),
        &none,
        |(), _| None,
    )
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
