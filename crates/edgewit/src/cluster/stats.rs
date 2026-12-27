//! `_nodes/stats` and what else is asked of each node, and the stats of asynchronous searches, in a cluster (ADR 0022,
//! 0397): every node the request selects reports its own entry, and the coordinating node joins them. (`_stats` runs on every data node and its counts add up: see
//! [`super::route::Kind::Broadcast`].)

use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use serde_json::Value;

use super::route::{Context, fill, forward, run_here, sum_into};
use crate::{
    nodes::{neural_stats, prune},
    params, render,
};

/// Where the stats of asynchronous searches are, by node.
const ASYNC_SEARCH: &str = "/_plugins/_asynchronous_search/_nodes";

/// Where the statistics of vector searches are, by node (ADR 0401).
const KNN: &str = "/_plugins/_knn";

/// Where the certificates of the nodes are (ADR 0399).
const CERTIFICATES: &str = "/_plugins/_security/api/certificates";

/// The uploads of maps that each node answered (ADR 0440).
const UPLOADS: &str = "/_plugins/geospatial/_upload/stats";

/// Where the numbers of the models are, by node (ADR 0371).
const MODELS: &str = "/_plugins/_ml";

/// Where a node says how its models are doing.
const PROFILE: &str = "/_plugins/_ml/profile";

/// Where the numbers of neural search and of learning to rank are, by node (ADR 0372).
const NEURAL: &str = "/_plugins/_neural";
const LTR: &str = "/_plugins/_ltr";

/// Whether the path of `segments` asks something of each node of `_nodes`.
pub(super) fn asks_nodes(segments: &[&str]) -> bool {
    Asked::of(segments).is_some_and(|asked| asked.base == NODES)
}

/// Where the nodes are.
const NODES: &str = "/_nodes";

/// What a request asks of which nodes.
struct Asked<'a> {
    base: &'static str,
    filter: Option<&'a str>,
    what: &'a str,
    rest: &'a [&'a str],
}

/// How the answers of the nodes become one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Join {
    /// Numbers add up, and `_nodes` says how many answered.
    Sum,
    /// Each node adds what the others do not say.
    Fill,
}

impl<'a> Asked<'a> {
    fn of(segments: &'a [&'a str]) -> Option<Self> {
        let is_known = |what: &str| {
            matches!(
                what,
                "stats" | "usage" | "hot_threads" | "reload_secure_settings"
            )
        };
        let (base, filter, what, rest) = match segments {
            ["_nodes", what, rest @ ..] if is_known(what) => (NODES, None, *what, rest),
            ["_nodes", filter, what, rest @ ..] if is_known(what) => {
                (NODES, Some(*filter), *what, rest)
            }
            ["_cluster", "nodes", what @ "hot_threads"] => (NODES, None, *what, [].as_slice()),
            ["_cluster", "nodes", filter, what @ "hot_threads"] => {
                (NODES, Some(*filter), *what, [].as_slice())
            }
            ["_plugins", "_knn", what @ "stats", rest @ ..] => (KNN, None, *what, rest),
            ["_plugins", "_knn", filter, what @ "stats", rest @ ..] => {
                (KNN, Some(*filter), *what, rest)
            }
            ["_plugins", "_ml", what @ "stats", rest @ ..] => (MODELS, None, *what, rest),
            // Its nodes are only in the body, which each of them reads.
            ["_plugins", "_ml", "profile", ..] => (PROFILE, None, "", [].as_slice()),
            ["_plugins", "_ml", filter, what @ "stats", rest @ ..] => {
                (MODELS, Some(*filter), *what, rest)
            }
            ["_plugins", "_neural", what @ "stats", rest @ ..] => (NEURAL, None, *what, rest),
            ["_plugins", "_neural", filter, what @ "stats", rest @ ..] => {
                (NEURAL, Some(*filter), *what, rest)
            }
            ["_plugins", "_ltr", what @ "stats", rest @ ..] => (LTR, None, *what, rest),
            ["_plugins", "_ltr", filter, what @ "stats", rest @ ..] => {
                (LTR, Some(*filter), *what, rest)
            }
            ["_plugins", _, what @ "stats"] => (ASYNC_SEARCH, None, *what, [].as_slice()),
            ["_plugins", _, "_nodes", filter, what @ "stats"] => {
                (ASYNC_SEARCH, Some(*filter), *what, [].as_slice())
            }
            ["_plugins", "_security", "api", "certificates"] => {
                (CERTIFICATES, None, "", [].as_slice())
            }
            ["_plugins", "_security", "api", "certificates", filter] => {
                (CERTIFICATES, Some(*filter), "", [].as_slice())
            }
            _ => return None,
        };
        Some(Self {
            base,
            filter,
            what,
            rest,
        })
    }

    fn join(&self) -> Join {
        if [MODELS, PROFILE, NEURAL, LTR].contains(&self.base) {
            Join::Fill
        } else {
            Join::Sum
        }
    }

    /// The path that asks the node `id`; `path` is that of the request.
    fn path(&self, id: &str, path: &str) -> String {
        if self.base == PROFILE {
            return path.to_owned();
        }
        let parts = [&[id, self.what], self.rest].concat();
        let parts = parts.iter().filter(|part| !part.is_empty());
        parts.fold(self.base.to_owned(), |path, part| path + "/" + part)
    }
}

/// The live members that `filter` selects.
fn members(context: &Context, filter: Option<&str>) -> Vec<Member> {
    let cluster = &context.cluster;
    let manager = cluster.manager().map(|member| member.id);
    let state = cluster.state();
    let selected = state.live_members().filter(|member| {
        let is_manager = manager.as_ref() == Some(&member.id);
        filter.is_none_or(|list| {
            crate::nodes::selects_member(member, is_manager, &cluster.local.id, list)
        })
    });
    selected.cloned().collect()
}

/// Runs what a request asks of nodes on each one it selects.
pub async fn nodes(context: &Arc<Context>, request: Request) -> Response {
    match request.uri().path() {
        prune::FILES | prune::BLOCKS => return empty_caches(context, request).await,
        UPLOADS => return uploads(context, request).await,
        _ => {}
    }
    let (parts, body) = request.into_parts();
    let path = parts.uri.path().trim_start_matches('/');
    let segments: Vec<&str> = path.split('/').collect();
    let Some(mut asked) = Asked::of(&segments) else {
        return run_here(context, Request::from_parts(parts, body)).await;
    };
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if asked.base == MODELS && !body.is_empty() {
        // Then the body names the nodes, and the path does not matter.
        asked.filter = None;
    }
    let ids = asked.filter.and_then(neural_stats::ids);
    if asked.base == NEURAL {
        asked.filter = ids.as_deref();
    }
    let join = asked.join();
    let query = parts.uri.query().map(|query| format!("?{query}"));
    let query = query.unwrap_or_default();
    let each = if asked.base == NEURAL {
        format!("?{}", neural_stats::RAW)
    } else {
        query.clone()
    };
    let cluster = &context.cluster;
    let selected = members(context, asked.filter);
    let answers = futures_util::future::join_all(selected.iter().map(|member| {
        let mut request = Request::new(Body::from(body.clone()));
        *request.method_mut() = parts.method.clone();
        *request.uri_mut() = format!("{}{each}", asked.path(&member.id, parts.uri.path()))
            .parse()
            .unwrap_or_default();
        *request.headers_mut() = parts.headers.clone();
        request.headers_mut().remove(header::CONTENT_LENGTH);
        async move {
            if member.id == cluster.local.id {
                run_here(context, request).await
            } else {
                forward(context, member, request).await
            }
        }
    }))
    .await;
    if asked.what == "hot_threads" {
        return texts(context, Request::from_parts(parts, Body::empty()), answers).await;
    }
    let Some((merged, failed)) = together(answers, join).await else {
        // A bad metric or parameter: this node's own answer to the request as sent, with its path.
        let mut request = Request::from_parts(parts, Body::from(body));
        request.headers_mut().remove(header::CONTENT_LENGTH);
        return run_here(context, request).await;
    };
    let Some(mut merged) = merged else {
        // Nothing selected (or nobody answered): this node's own answer, with its errors.
        let mut request = Request::from_parts(parts, Body::from(body));
        request.headers_mut().remove(header::CONTENT_LENGTH);
        return run_here(context, request).await;
    };
    if asked.base == NEURAL {
        let names = asked.rest.join("/");
        merged = match neural_stats::joined(&parts.uri, &names, merged) {
            Ok(joined) => joined,
            Err(refused) => return refused.into_response(),
        };
    }
    if merged.get("_nodes").is_some() {
        merged["_nodes"]["total"] = (selected.len()).into();
        merged["_nodes"]["successful"] = (selected.len() - failed).into();
        merged["_nodes"]["failed"] = failed.into();
    }
    let pretty = query.contains("pretty");
    let text = if pretty {
        serde_json::to_string_pretty(&merged).unwrap_or_default()
    } else {
        merged.to_string()
    };
    let mut response = Response::new(Body::from(text));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json; charset=UTF-8"),
    );
    if failed > 0
        && merged["nodes"]
            .as_object()
            .is_none_or(serde_json::Map::is_empty)
    {
        *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    }
    response.into_response()
}

/// What `selected` answer to `ask`, added up, with those that did not answer; `Err` with an answer that refuses it.
async fn added(
    context: &Arc<Context>,
    selected: &[Member],
    ask: impl Fn(&Member) -> Request,
) -> Result<(Value, Vec<String>), Response> {
    let mut merged = Value::Null;
    let mut failed = Vec::new();
    for member in selected {
        let answer = if member.id == context.cluster.local.id {
            run_here(context, ask(member)).await
        } else {
            forward(context, member, ask(member)).await
        };
        if answer.status().is_client_error() {
            return Err(answer);
        }
        let is_done = answer.status().is_success();
        let bytes = to_bytes(answer.into_body(), usize::MAX).await;
        let told = bytes.ok().filter(|_| is_done);
        match told.and_then(|bytes| serde_json::from_slice(&bytes).ok()) {
            Some(told) if merged.is_null() => merged = told,
            Some(told) => sum_into(&mut merged, told),
            None => failed.push(member.id.clone()),
        }
    }
    if merged.is_null() {
        let why = format!("the nodes {failed:?} did not answer");
        return Err((StatusCode::SERVICE_UNAVAILABLE, why).into_response());
    }
    Ok((merged, failed))
}

/// The `answers` of the nodes as one, with how many of them failed; `None` when a node refuses the request.
async fn together(answers: Vec<Response>, join: Join) -> Option<(Option<Value>, usize)> {
    let mut merged: Option<Value> = None;
    let mut failed = 0;
    for answer in answers {
        if answer.status().is_client_error() {
            return None;
        }
        let ok = answer.status().is_success();
        let Ok(bytes) = to_bytes(answer.into_body(), usize::MAX).await else {
            failed += 1;
            continue;
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) if ok => match &mut merged {
                Some(merged) if join == Join::Fill => fill(merged, value),
                Some(merged) => sum_into(merged, value),
                None => merged = Some(value),
            },
            _ => failed += 1,
        }
    }
    Some((merged, failed))
}

/// Empties the cache of each `warm` node that `request` names.
async fn empty_caches(context: &Arc<Context>, request: Request) -> Response {
    let query = params::pairs(request.uri());
    let path = request.uri().path().to_owned();
    let names = prune::names(&path);
    let mut selected = members(context, prune::wanted(&query, names));
    selected.retain(Member::is_warm);
    if selected.is_empty() {
        // This node's own answer: it is none of them either.
        return run_here(context, request).await;
    }
    let bare = params::without(request.uri(), names);
    let bare = bare.as_ref().unwrap_or(request.uri()).query();
    let others = bare.map(|query| format!("&{query}")).unwrap_or_default();
    let (parts, _) = request.into_parts();
    let ask = |member: &Member| {
        let mut asked = Request::from_parts(parts.clone(), Body::empty());
        *asked.uri_mut() = format!("{path}?nodes={}{others}", member.id)
            .parse()
            .unwrap_or_default();
        asked
    };
    let (mut merged, failed) = match added(context, &selected, ask).await {
        Ok(added) => added,
        Err(answer) => return answer,
    };
    merged["summary"]["total_nodes_targeted"] = selected.len().into();
    merged["summary"]["failed_nodes"] = failed.len().into();
    render::json(&merged, render::is_pretty(&query).unwrap_or(false))
}

/// The uploads of maps of every node. One that does not answer is left out, as in OpenSearch.
async fn uploads(context: &Arc<Context>, request: Request) -> Response {
    let query = params::pairs(request.uri());
    let (parts, _) = request.into_parts();
    let ask = |_: &Member| Request::from_parts(parts.clone(), Body::empty());
    match added(context, &members(context, None), ask).await {
        Ok((merged, _)) => render::json(&merged, render::is_pretty(&query).unwrap_or(false)),
        Err(answer) => answer,
    }
}

/// The texts of `answers` one after the other; this node's own answer to `request` when one is refused. A node that does
/// not answer is left out, as in OpenSearch.
async fn texts(context: &Arc<Context>, request: Request, answers: Vec<Response>) -> Response {
    if answers.is_empty()
        || answers
            .iter()
            .any(|answer| answer.status().is_client_error())
    {
        return run_here(context, request).await;
    }
    let mut all = Vec::new();
    for answer in answers {
        if answer.status().is_success()
            && let Ok(text) = to_bytes(answer.into_body(), usize::MAX).await
        {
            all.extend_from_slice(&text);
        }
    }
    ([(header::CONTENT_TYPE, "text/plain; charset=UTF-8")], all).into_response()
}
