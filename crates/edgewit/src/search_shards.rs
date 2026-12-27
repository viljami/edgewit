//! `GET` and `POST /_search_shards` and `/{index}/_search_shards`: the shard copies a search of those indices may read,
//! in the order it prefers them.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search-shards/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::state::{ClusterState, Kind};
use edgewit_core::{
    alias::named::Named,
    engine::Engine,
    error::IndexError,
    search::{request, slice::Slice},
    settings::Level,
};
use serde_json::{Map, Value, json};

use crate::{
    cluster::{Cluster, search::plan::resolved},
    cluster_state::copies::{self, Copy, nodes},
    error::OpenSearchError,
    index_options::{Closed, available_or_none},
    indices::blocking,
    node::Node,
    params,
    preference::{Candidate, Pick, Preference},
    render,
    wildcards::open_by_default,
};

type Params = Query<Vec<(String, String)>>;

/// The parameters besides the global ones. `local` changes nothing: a node always answers from its own copy of the
/// cluster state.
const ALLOWED: &[&str] = &[
    "allow_no_indices",
    "expand_wildcards",
    "ignore_unavailable",
    "local",
    "preference",
    "routing",
];

/// Handles `GET /_search_shards`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value.
#[utoipa::path(
    get,
    path = "/_search_shards",
    responses((status = 200, description = "The copies a search reads.", content_type = "application/json"))
)]
pub async fn get_all(
    at: At,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    answer(at, "_all", (&uri, query, &body)).await
}

/// Handles `POST /_search_shards`, the same as `GET`.
///
/// # Errors
///
/// As `GET`.
#[utoipa::path(
    post,
    path = "/_search_shards",
    responses((status = 200, description = "The copies a search reads.", content_type = "application/json"))
)]
pub async fn post_all(
    at: At,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    answer(at, "_all", (&uri, query, &body)).await
}

/// Handles `GET /{index}/_search_shards`. A missing index is left out.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value.
#[utoipa::path(
    get,
    path = "/{index}/_search_shards",
    params(("index" = String, Path, description = "An index expression.")),
    responses((status = 200, description = "The copies a search reads.", content_type = "application/json"))
)]
pub async fn get(
    at: At,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    answer(at, &index, (&uri, query, &body)).await
}

/// Handles `POST /{index}/_search_shards`, the same as `GET`.
///
/// # Errors
///
/// As `GET`.
#[utoipa::path(
    post,
    path = "/{index}/_search_shards",
    params(("index" = String, Path, description = "An index expression.")),
    responses((status = 200, description = "The copies a search reads.", content_type = "application/json"))
)]
pub async fn post(
    at: At,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    answer(at, &index, (&uri, query, &body)).await
}

/// Where the shards are looked up.
type At = (
    State<Arc<Engine>>,
    State<Arc<Node>>,
    State<Option<Arc<Cluster>>>,
);

async fn answer(
    (State(engine), State(node), State(cluster)): At,
    expr: &str,
    (uri, mut query, body): (&Uri, Vec<(String, String)>, &Bytes),
) -> Result<Response, Response> {
    params::check(uri, &query, ALLOWED)?;
    let slice = slice(body)?;
    let pretty = render::is_pretty(&query)?;
    params::boolean(&query, "local")?;
    let preference = Preference::parse(&query).map_err(OpenSearchError::from)?;
    let mut pick = preference.copy.clone();
    // Unlike a search, this leaves missing indices out unless told otherwise.
    query.insert(0, ("ignore_unavailable".to_owned(), "true".to_owned()));
    let expr = open_by_default(&query, expr);
    let expr = available_or_none(engine.catalog(), &query, &expr, Closed::LeftOut)?;
    let state = cluster.as_ref().map(|cluster| cluster.state());
    if let (Some(cluster), Some(state)) = (&cluster, &state) {
        let manager = cluster.manager().map(|member| member.id);
        pick = resolved(&pick, state, &node.id, manager.as_deref());
    }
    let body = blocking(move || {
        shards(
            &engine,
            &node,
            state.as_deref(),
            &expr,
            (&preference, &pick),
            slice.as_ref(),
        )
    });
    Ok(render::json(&body.await?, pretty))
}

/// The `slice` of a body, which is that of a search: nothing else in it changes the answer, as in OpenSearch.
fn slice(body: &[u8]) -> Result<Option<Slice>, OpenSearchError> {
    let body = request::body(body)?;
    Ok(request::search(body.as_ref(), None, None)?.slice)
}

fn shards(
    engine: &Engine,
    node: &Node,
    state: Option<&ClusterState>,
    expr: &str,
    (preference, pick): (&Preference, &Pick),
    slice: Option<&Slice>,
) -> Result<Value, IndexError> {
    let catalog = engine.catalog();
    let only = preference.only();
    let routes = only.routes(engine, expr);
    let mut how = catalog.named(expr);
    let turn = Preference::turn();
    let (mut groups, mut indices) = (Vec::new(), Map::new());
    let mut names = catalog.resolve_for(expr, Level::Read)?;
    names.sort();
    for meta in names.iter().filter_map(|name| catalog.get(name)) {
        let all = copies::of(&meta, &node.id, state);
        let mut asked: Vec<&[Copy]> = all.chunk_by(|a, b| a.shard == b.shard).collect();
        asked.retain(|copies| only.keeps(&routes, &meta, copies[0].shard));
        let count = asked.len();
        for (place, copies) in asked.into_iter().enumerate() {
            if slice.is_none_or(|slice| slice.reads(place, count)) {
                let group = preferred(copies, (pick, turn), &node.id);
                if let (Pick::OnlyNodes(asked), true) = (&preference.copy, group.is_empty()) {
                    return Err(nowhere(asked, &meta.name, copies[0].shard));
                }
                groups.push(group);
            }
        }
        let through = how.remove(&meta.name).unwrap_or_default();
        indices.insert(meta.name, reached(through));
    }
    let mut held = nodes(node, state);
    if let Value::Object(held) = &mut held {
        held.retain(|id, _| groups.iter().flatten().any(|copy| copy["node"] == **id));
    }
    Ok(json!({ "nodes": held, "indices": indices, "shards": groups }))
}

/// The started ones of `copies`, all of one shard, that `pick` leaves on `turn`, the best first.
fn preferred(copies: &[Copy], (pick, turn): (&Pick, usize), local: &str) -> Vec<Value> {
    let started = copies.iter().filter(|copy| !copy.initializing);
    let mut left: Vec<Candidate<'_>> = started
        .filter_map(|copy| {
            Some(Candidate {
                node: copy.node.as_deref()?,
                primary: copy.kind == Kind::Primary,
                search: copy.kind == Kind::Search,
            })
        })
        .collect();
    let mut order = Vec::new();
    while let Some(best) = pick.pick(&left, local, copies[0].shard, turn) {
        left.retain(|copy| *copy != best);
        let copy = copies
            .iter()
            .find(|copy| copy.node.as_deref() == Some(best.node));
        order.extend(copy.map(Copy::render));
    }
    order
}

/// No node of `asked` holds shard `number` of `index`.
fn nowhere(asked: &[String], index: &str, number: u32) -> IndexError {
    IndexError::illegal_argument(format!(
        "no data nodes with criteria [{}] found for shard: [{index}][{number}]",
        asked.join(","),
    ))
}

/// How the expression reaches an index: through which aliases, with which filter.
fn reached(named: Named) -> Value {
    let mut shown = json!({});
    if !named.aliases.is_empty() {
        shown["aliases"] = named.aliases.into();
    }
    if let Some(filter) = named.filter {
        shown["filter"] = filter;
    }
    shown
}
