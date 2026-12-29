//! `GET /_plugins/_alerting/remote/indexes`: the indices of this cluster and of others that a monitor could look at, which
//! OpenSearch Dashboards offers to choose from (ADR 0464).

use std::time::Instant;

use axum::{
    Extension,
    extract::{Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_alerting::{Refusal, limits};
use edgewit_security::user::User;
use serde_json::{Map, Value, json};

use super::{Params, clusters::ask, monitors::refused, teams::Team};
use crate::{
    cluster::{Cluster, ccs::split},
    internal::{Failed, as_user, send_with},
    params,
    remote::configured,
    render,
    security::Caller,
    sm_jobs::encode,
    state::AppState,
};

/// Handles `GET /_plugins/_alerting/remote/indexes`.
///
/// # Errors
///
/// 400 for a name that no index can have, 403 while monitors may not look at other clusters.
#[utoipa::path(
    get,
    path = "/_plugins/_alerting/remote/indexes",
    params(
        ("indexes" = String, Query, description = "Names and patterns of indices, those of other clusters as `cluster:index`."),
        ("include_mappings" = Option<bool>, Query, description = "Whether to show the mappings too.")
    ),
    responses(
        (status = 200, description = "Each cluster with an index that fits: its health, how long it took to answer, and its `indexes`."),
        (status = 400, description = "A name that no index can have."),
        (status = 403, description = "`plugins.alerting.cross_cluster_monitoring_enabled` is off.")
    )
)]
pub async fn list(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["include_mappings", "indexes"])?;
    let pretty = render::is_pretty(&query)?;
    let shows_mappings = params::boolean(&query, "include_mappings")?.unwrap_or(false);
    if !limits::get().clusters {
        return Err(refused(Refusal::status(403, "Remote monitoring is not enabled.")).into());
    }
    let team = Team::of(&state, caller.as_ref());
    team.check().map_err(refused)?;
    let names = params::last(&query, "indexes").unwrap_or_default();
    if !are_patterns(names) {
        return Err(refused(Refusal::bad("Indexes includes an invalid pattern.")).into());
    }
    let user = caller.map(|caller| caller.0.0.user.clone());
    let cluster = state.cluster.as_deref();
    let remotes = cluster.map(|cluster| configured(&cluster.settings.flat()));
    let remotes = remotes.unwrap_or_default();
    let aliases: Vec<&str> = remotes.keys().map(String::as_str).collect();
    let mut split = split(names, &aliases);
    // What is left names a cluster that nobody knows.
    split.local.retain(|name| !name.contains(':'));
    let mut found = Map::new();
    if !split.local.is_empty() {
        let own = Place {
            state: &state,
            user: user.as_ref(),
            remote: None,
        };
        let shown = own.show(&split.local, shows_mappings).await;
        let shown =
            shown.map_err(|failed| refused(Refusal::status(failed.status, failed.reason)))?;
        found.extend(shown.map(|shown| (state.node.cluster_name.clone(), shown)));
    }
    for (name, indices) in &split.remote {
        let place = Place {
            state: &state,
            user: user.as_ref(),
            remote: cluster.map(|cluster| (cluster, name.as_str())),
        };
        // One that does not answer has nothing to offer, as in OpenSearch.
        if let Ok(Some(shown)) = place.show(indices, shows_mappings).await {
            found.insert(name.clone(), shown);
        }
    }
    Ok(render::json(&Value::Object(found), pretty))
}

/// Whether `names`, with commas between them, are some that can be asked for.
fn are_patterns(names: &str) -> bool {
    let mut names = names.split(',').filter(|name| !name.is_empty()).peekable();
    names.peek().is_some() && names.all(is_pattern)
}

/// Whether `name` can be asked for: an index or a pattern, after the name or pattern of a cluster if there is one.
fn is_pattern(name: &str) -> bool {
    let (cluster, index) = name
        .rsplit_once(':')
        .map_or((None, name), |(cluster, index)| (Some(cluster), index));
    let of_index = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "._*-".contains(c);
    let of_cluster = |c: char| c.is_ascii_alphanumeric() || "_*-:".contains(c);
    let is_start = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '*';
    (1..=255).contains(&index.len())
        && index.chars().all(of_index)
        && cluster.is_none_or(|cluster| {
            cluster.len() <= 255
                && cluster.starts_with(is_start)
                && cluster.chars().all(of_cluster)
                && cluster.matches(':').count() < 2
        })
}

/// A cluster, and who asks it.
struct Place<'a> {
    state: &'a AppState,
    user: Option<&'a User>,
    /// This node's cluster and the name of the other one; none for the own.
    remote: Option<(&'a Cluster, &'a str)>,
}

impl Place<'_> {
    async fn get(&self, path: &str) -> Result<Value, Failed> {
        if let Some((cluster, name)) = self.remote {
            return ask(Some(cluster), name, path, self.user).await;
        }
        let node = &self.state.node;
        let api = node.alerting.api().map_err(|error| Failed {
            status: error.status().as_u16(),
            reason: error.reason().to_owned(),
        })?;
        let (api, extensions) = as_user(node, &api, self.user, "request")?;
        send_with(api, Method::GET, path, None, extensions).await
    }

    /// The indices and aliases that fit `patterns`; none when nothing does.
    async fn show(
        &self,
        patterns: &[String],
        shows_mappings: bool,
    ) -> Result<Option<Value>, Failed> {
        let named = match self
            .get(&format!("/_resolve/index/{}", encode(&patterns.join(","))))
            .await
        {
            Err(failed) if failed.status == 404 => return Ok(None),
            named => named?,
        };
        let both = ["indices", "aliases"]
            .iter()
            .filter_map(|kind| named[*kind].as_array())
            .flatten()
            .filter_map(|found| found["name"].as_str());
        let both: Vec<&str> = both.collect();
        if both.is_empty() {
            return Ok(None);
        }
        let list = encode(&both.join(","));
        let since = Instant::now();
        let health = self
            .get(&format!("/_cluster/health/{list}?level=indices"))
            .await?;
        let latency = u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mappings = if shows_mappings {
            self.get(&format!("/{list}/_mapping")).await?
        } else {
            Value::Null
        };
        let shown = both.iter().map(|name| {
            let mappings = &mappings[*name]["mappings"];
            let index = json!({
                "name": name,
                "health": upper(&health["indices"][*name]["status"]),
                "mappings": if mappings.is_null() { json!({}) } else { mappings.clone() },
            });
            ((*name).to_owned(), index)
        });
        let cluster = self
            .remote
            .map_or(self.state.node.cluster_name.as_str(), |(_, name)| name);
        Ok(Some(json!({
            "cluster": cluster,
            "health": upper(&health["status"]),
            "hub_cluster": self.remote.is_none(),
            "latency": latency,
            "indexes": shown.collect::<Map<_, _>>(),
        })))
    }
}

/// A status as this API writes it.
fn upper(status: &Value) -> Option<String> {
    status.as_str().map(str::to_ascii_uppercase)
}

#[cfg(test)]
mod tests;
