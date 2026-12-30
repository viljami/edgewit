//! Cross-cluster search (ADR 0086): `alias:index` in a search's index expression names indices of the remote cluster
//! `alias` (ADR 0085). The coordinating node gathers the query phase of its own shards and asks one node of each
//! remote cluster, over the transport, for the partials of that cluster's shards. Every partial is then reduced
//! together, as one cluster's are, so hits, totals and aggregations come out as if the indices were local; remote
//! hits and indices are named `alias:index`. This is OpenSearch's search with `ccs_minimize_roundtrips=false`.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_cluster::client::Reply;
use edgewit_core::{
    catalog::glob_matches,
    engine::Engine,
    search::{partial::ShardPartial, request::SearchRequest},
};
use edgewit_security::user::User;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Cluster,
    route::Context,
    search::{
        FailedShard, Gathered, ShardSearch, all_shards_failed, failed, gather,
        late::{self, Left},
        reduce,
    },
};
use crate::{
    error::OpenSearchError,
    preference::{Only, Pick, Preference},
    remote::{Remote, configured},
    security::on_behalf,
};

/// The transport path a remote cluster's node serves.
pub const PATH: &str = "/_cluster_internal/remote_search";

/// How long a remote cluster may take for its shards.
const TIMEOUT: Duration = Duration::from_secs(120);

/// The permission a remote cluster checks for its part of a search.
const SEARCH: &str = "indices:data/read/search";

/// What a coordinating node asks a node of a remote cluster.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteSearch {
    /// The search, its `index` the expression for that cluster.
    pub search: ShardSearch,
    /// The user who searches, when security is on where the search came from.
    pub user: Option<RemoteUser>,
}

/// The user of a request from another cluster: the remote cluster maps its own roles to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteUser {
    pub name: String,
    pub backend_roles: Vec<String>,
}

impl RemoteUser {
    /// The signed-in `user`, as another cluster sees it.
    #[must_use]
    pub fn of(user: &User) -> Self {
        Self {
            name: user.name.clone(),
            backend_roles: user.backend_roles.clone(),
        }
    }
}

/// A remote cluster's answer, in `postcard`; the index metadata as JSON text, since it holds mappings `postcard`
/// cannot read back.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RemoteAnswer {
    Search {
        partials: Vec<ShardPartial>,
        metas: String,
        failed: Vec<(String, u32)>,
    },
    Failed {
        status: u16,
        body: String,
    },
}

/// An index expression split by cluster: the local part, and each remote alias's part.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Split {
    pub local: Vec<String>,
    pub remote: BTreeMap<String, Vec<String>>,
}

/// Splits `expr` as OpenSearch does: `cluster:index` goes to every remote whose alias the `cluster` pattern matches;
/// a name whose prefix matches no remote stays local.
#[must_use]
pub fn split(expr: &str, aliases: &[&str]) -> Split {
    let mut out = Split::default();
    for part in expr
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let matched: Vec<&str> = part
            .split_once(':')
            .map(|(cluster, _)| {
                aliases
                    .iter()
                    .copied()
                    .filter(|alias| glob_matches(cluster, alias))
                    .collect()
            })
            .unwrap_or_default();
        match part.split_once(':') {
            Some((_, index)) if !matched.is_empty() => {
                for alias in matched {
                    out.remote
                        .entry(alias.to_owned())
                        .or_default()
                        .push(index.to_owned());
                }
            }
            _ => out.local.push(part.to_owned()),
        }
    }
    out
}

/// The remote clusters with addresses, by alias.
fn remotes(cluster: &Cluster) -> BTreeMap<String, Remote> {
    configured(&cluster.settings.flat())
        .into_iter()
        .filter(|(_, remote)| !remote.addresses().is_empty())
        .collect()
}

/// The search to run for the index expression `index`, before it is split by cluster.
#[must_use]
pub fn ask(index: &str, body: &[u8], dfs: bool) -> ShardSearch {
    ShardSearch {
        index: index.to_owned(),
        body: body.to_vec(),
        from: None,
        size: None,
        dfs,
        count: false,
        shards: Vec::new(),
        kept: None,
    }
}

/// Whether `index` names an index of a remote cluster.
#[must_use]
pub fn names_remote(cluster: &Cluster, index: &str) -> bool {
    let remotes = remotes(cluster);
    let aliases: Vec<&str> = remotes.keys().map(String::as_str).collect();
    !split(index, &aliases).remote.is_empty()
}

/// Runs `parsed` over this cluster and the remote clusters `request.index` names: the `_search` answer without
/// `took`.
///
/// # Errors
///
/// A cluster's error, or a remote that does not answer and may not be skipped.
pub async fn search(
    cluster: &Arc<Cluster>,
    engine: &Arc<Engine>,
    request: ShardSearch,
    parsed: SearchRequest,
    user: Option<&User>,
) -> Result<Value, Response> {
    let remotes = remotes(cluster);
    let aliases: Vec<&str> = remotes.keys().map(String::as_str).collect();
    let split = split(&request.index, &aliases);
    if edgewit_core::search::partial::needs_one_node(&parsed) {
        return Err(OpenSearchError::illegal_argument(
            "collapse and top_hits are not supported in a search across clusters (ADR 0086)",
        )
        .into());
    }
    let mut all = Gathered {
        partials: Vec::new(),
        metas: BTreeMap::new(),
        failed: Vec::new(),
        late: false,
    };
    let left = Left::to_find(parsed.timeout);
    if !split.local.is_empty() {
        let local = ShardSearch {
            index: split.local.join(","),
            ..request.clone()
        };
        let mut gathered =
            gather(cluster, engine, &local, &Only::default(), &Pick::default()).await?;
        all.partials.append(&mut gathered.partials);
        all.metas.append(&mut gathered.metas);
        all.failed.append(&mut gathered.failed);
        all.late |= gathered.late;
    }
    let user = user.map(RemoteUser::of);
    let (mut successful, mut skipped) = (usize::from(!split.local.is_empty()), 0);
    for (alias, indices) in &split.remote {
        let remote = &remotes[alias];
        let ask = RemoteSearch {
            search: ShardSearch {
                index: indices.join(","),
                body: left.limit(request.body.clone()),
                ..request.clone()
            },
            user: user.clone(),
        };
        match ask_remote(cluster, remote, &ask).await {
            Ok(gathered) => {
                successful += 1;
                add_remote(&mut all, alias, gathered);
            }
            Err(_) if remote.skip_unavailable => skipped += 1,
            Err(response) => return Err(response),
        }
    }
    for meta in all.metas.values_mut() {
        meta.scripts = engine.shelf();
    }
    let total = successful + skipped;
    let mut body = reduce(all, parsed).await?;
    body["_clusters"] = json!({"total": total, "successful": successful, "skipped": skipped});
    Ok(body)
}

/// Adds a remote cluster's partials, naming its indices and hits `alias:index`.
fn add_remote(all: &mut Gathered, alias: &str, gathered: Gathered) {
    all.late |= gathered.late;
    let named = |index: &str| format!("{alias}:{index}");
    for mut partial in gathered.partials {
        partial.index = named(&partial.index);
        for hit in &mut partial.hits {
            if let Ok(mut rendered) = serde_json::from_str::<Value>(&hit.rendered) {
                rendered["_index"] = json!(partial.index);
                hit.rendered = rendered.to_string();
            }
        }
        all.partials.push(partial);
    }
    for (name, mut meta) in gathered.metas {
        meta.name = named(&name);
        all.metas.insert(meta.name.clone(), meta);
    }
    all.failed
        .extend(gathered.failed.into_iter().map(|shard| FailedShard {
            index: named(&shard.index),
            ..shard
        }));
}

/// Asks the nodes of `remote` in turn until one runs `ask`.
async fn ask_remote(
    cluster: &Cluster,
    remote: &Remote,
    ask: &RemoteSearch,
) -> Result<Gathered, Response> {
    let body = postcard::to_allocvec(ask).map_err(|err| failed(500, err.to_string()))?;
    let reply = send(cluster, remote, PATH, body, TIMEOUT).await?;
    match postcard::from_bytes::<RemoteAnswer>(&reply.body) {
        Ok(RemoteAnswer::Search {
            partials,
            metas,
            failed: missing,
        }) => Ok(Gathered {
            partials,
            metas: serde_json::from_str(&metas).map_err(|err| failed(500, err.to_string()))?,
            failed: missing
                .into_iter()
                .map(|(index, number)| FailedShard {
                    index,
                    number,
                    refusal: None,
                })
                .collect(),
            late: late::stopped(&reply.headers),
        }),
        Ok(RemoteAnswer::Failed { status, body }) => Err(failed(status, body)),
        Err(err) => Err(failed(500, err.to_string())),
    }
}

/// Sends `body` to `path` on the nodes of `remote` in turn, until one answers with success: its reply.
///
/// # Errors
///
/// OpenSearch's `connect_transport_exception` (500) when no node answers.
pub(crate) async fn send(
    cluster: &Cluster,
    remote: &Remote,
    path: &str,
    body: Vec<u8>,
    timeout: Duration,
) -> Result<Reply, Response> {
    let mut last = format!("no address for remote cluster [{}]", remote.alias);
    for addr in remote.addresses() {
        let reply = cluster
            .client
            .send(
                &addr,
                Method::POST,
                path,
                &HeaderMap::new(),
                Bytes::from(body.clone()),
                timeout,
            )
            .await;
        match reply {
            Ok(reply) if reply.status.is_success() => return Ok(reply),
            Ok(reply) => last = String::from_utf8_lossy(&reply.body).into_owned(),
            Err(err) => last = err.to_string(),
        }
    }
    Err(unreachable(&format!(
        "unable to reach remote cluster [{}]: {last}",
        remote.alias
    )))
}

/// OpenSearch's `connect_transport_exception`, for a remote cluster no node of which answers.
fn unreachable(reason: &str) -> Response {
    let cause = json!({"type": "connect_transport_exception", "reason": reason});
    failed(
        500,
        json!({"error": {"root_cause": [cause.clone()], "type": cause["type"], "reason": reason}, "status": 500})
            .to_string(),
    )
}

/// The transport endpoint: this cluster's part of another cluster's search, as the user it names may read it.
pub async fn endpoint(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    let Ok(ask) = postcard::from_bytes::<RemoteSearch>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let found = run(&context, &ask).await;
    let late = found.as_ref().is_ok_and(|gathered| gathered.late);
    let answer = match found {
        // The shards travel without the reason they failed for, so a search that every node refused is one error.
        Ok(gathered) if refused_whole(&gathered) => {
            as_answer(all_shards_failed("query", &gathered.failed)).await
        }
        Ok(gathered) => match serde_json::to_string(&gathered.metas) {
            Ok(metas) => RemoteAnswer::Search {
                partials: gathered.partials,
                metas,
                failed: gathered
                    .failed
                    .into_iter()
                    .map(|shard| (shard.index, shard.number))
                    .collect(),
            },
            Err(err) => RemoteAnswer::Failed {
                status: 500,
                body: err.to_string(),
            },
        },
        Err(response) => as_answer(response).await,
    };
    late::respond(&answer, late)
}

/// Whether every shard of the search was refused by a busy node.
fn refused_whole(gathered: &Gathered) -> bool {
    let mut failed = gathered.failed.iter();
    gathered.partials.is_empty()
        && !gathered.failed.is_empty()
        && failed.all(|shard| shard.refusal.is_some())
}

/// An error response, for the cluster that asked.
async fn as_answer(response: Response) -> RemoteAnswer {
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap_or_default();
    RemoteAnswer::Failed {
        status,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

/// Checks the user's permission with this cluster's roles, then gathers the search's partials here.
async fn run(context: &Arc<Context>, ask: &RemoteSearch) -> Result<Gathered, Response> {
    authorize(context, ask)?;
    gather(
        &context.cluster,
        &context.engine,
        &ask.search,
        &Only::default(),
        &Preference::default().copy,
    )
    .await
}

/// With security on here, the search needs a user whose roles here allow it, without document- or field-level
/// restrictions, which a search across clusters does not apply.
fn authorize(context: &Context, ask: &RemoteSearch) -> Result<(), OpenSearchError> {
    authorize_user(
        context,
        ask.user.as_ref(),
        SEARCH,
        &ask.search.index,
        "A search across clusters",
    )
}

/// With security on here, a request from another cluster needs a `user` whose roles here allow `action` on `index`,
/// without document- or field-level restrictions, which no request across clusters applies (ADR 0086, ADR 0087).
/// `what` names the request in the refusal.
///
/// # Errors
///
/// 403 without a user while security is on, for missing permissions, or for restrictions.
pub(crate) fn authorize_user(
    context: &Context,
    user: Option<&RemoteUser>,
    action: &'static str,
    index: &str,
    what: &str,
) -> Result<(), OpenSearchError> {
    let Some(layer) = context.cluster.security.get() else {
        if context.cluster.secured {
            return Err(OpenSearchError::security(
                "security is not ready for requests from other clusters",
            ));
        }
        return Ok(());
    };
    let Some(user) = user else {
        return Err(OpenSearchError::security(
            "a request from another cluster needs a user when security is on",
        ));
    };
    on_behalf::check(layer, user, action, index, what)
}

mod count;

pub use count::count;

#[cfg(test)]
mod tests;
