//! Remote clusters (ADR 0085): the `cluster.remote.<alias>.*` cluster settings that name another Edgewit cluster by
//! the transport addresses of its nodes, and `GET /_remote/info`, which says whether each one answers.
//! <https://docs.opensearch.org/3.10/api-reference/remote-info/>

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use serde_json::{Map, Value, json};

use crate::{cluster::Cluster, error::OpenSearchError, node::Node, params, render};

/// The prefix of every remote cluster setting.
pub const PREFIX: &str = "cluster.remote.";

/// OpenSearch's `cluster.remote.connections_per_cluster` default: the most nodes of a remote a node connects to.
const MAX_CONNECTIONS: usize = 3;

/// OpenSearch's `cluster.remote.<alias>.proxy_socket_connections` default.
const MAX_PROXY_SOCKETS: u64 = 18;

/// How long a node of a remote cluster may take to answer.
const PROBE: Duration = Duration::from_secs(2);

/// The settings of one remote cluster this module reads, by the part of the name after the alias.
const SETTINGS: &[&str] = &["seeds", "mode", "skip_unavailable", "proxy_address"];

/// How a node reaches a remote cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Through its seed nodes.
    Sniff,
    /// Through one address.
    Proxy,
}

/// A remote cluster, as its settings describe it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub alias: String,
    pub mode: Mode,
    pub seeds: Vec<String>,
    pub proxy_address: Option<String>,
    pub skip_unavailable: bool,
}

impl Remote {
    /// The transport addresses this node tries, in order.
    #[must_use]
    pub fn addresses(&self) -> Vec<String> {
        match self.mode {
            Mode::Sniff => self.seeds.clone(),
            Mode::Proxy => self.proxy_address.iter().cloned().collect(),
        }
    }

    /// Whether the remote has an address to reach: OpenSearch's "connection enabled".
    fn is_enabled(&self) -> bool {
        !self.addresses().is_empty()
    }
}

/// Whether `name` is a remote cluster setting Edgewit takes, such as `cluster.remote.edge.seeds`.
#[must_use]
pub fn is_setting(name: &str) -> bool {
    split(name).is_some()
}

/// A remote cluster setting's alias and the setting's part after it.
fn split(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix(PREFIX)?;
    let (alias, setting) = rest.split_once('.')?;
    SETTINGS.contains(&setting).then_some((alias, setting))
}

/// Checks a remote cluster setting's value and gives it as it is kept: `seeds` as a list, the rest as text.
///
/// # Errors
///
/// A 400 with OpenSearch's reason for a value the setting does not take.
pub fn check(name: &str, value: &Value) -> Result<Value, OpenSearchError> {
    let (alias, setting) = split(name).unwrap_or_default();
    if alias.is_empty() {
        return Err(OpenSearchError::illegal_argument(
            "remote clusters must not have the empty string as its key",
        ));
    }
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    match setting {
        "seeds" => {
            let seeds: Vec<String> = match value {
                Value::Array(items) => items.iter().map(text).collect(),
                Value::String(list) if list.is_empty() => Vec::new(),
                Value::String(list) => list.split(',').map(|seed| seed.trim().to_owned()).collect(),
                other => vec![text(other)],
            };
            for seed in &seeds {
                address(seed)?;
            }
            Ok(json!(seeds))
        }
        "proxy_address" => {
            let text = text(value);
            if !text.is_empty() {
                address(&text)?;
            }
            Ok(Value::String(text))
        }
        "mode" => {
            let text = text(value);
            if parse_mode(&text).is_none() {
                return Err(OpenSearchError::illegal_argument(format!(
                    "No enum constant org.opensearch.transport.RemoteConnectionStrategy.ConnectionStrategy.{}",
                    text.to_ascii_uppercase()
                )));
            }
            Ok(Value::String(text))
        }
        _ => {
            let text = text(value);
            if !matches!(text.as_str(), "true" | "false") {
                return Err(OpenSearchError::illegal_argument(format!(
                    "Failed to parse value [{text}] as only [true] or [false] are allowed."
                )));
            }
            Ok(Value::String(text))
        }
    }
}

fn parse_mode(text: &str) -> Option<Mode> {
    match text.to_ascii_lowercase().as_str() {
        "sniff" => Some(Mode::Sniff),
        "proxy" => Some(Mode::Proxy),
        _ => None,
    }
}

/// Refuses an address that is not `host:port`, with OpenSearch's reasons.
fn address(text: &str) -> Result<(), OpenSearchError> {
    let refused = |reason: String| Err(OpenSearchError::illegal_argument(reason));
    let Some((host, port)) = text.rsplit_once(':') else {
        return refused(format!(
            "remote hosts need to be configured as [host:port], found [{text}] instead"
        ));
    };
    match port.parse::<i64>() {
        Err(_) => refused("failed to parse port".to_owned()),
        Ok(port) if port <= 0 => refused(format!("port number must be > 0 but was: [{port}]")),
        Ok(_) if host.is_empty() => refused(format!("unknown host [{host}]")),
        Ok(_) => Ok(()),
    }
}

/// The remote clusters the flat settings `settings` describe, by alias, the ones without an address included.
#[must_use]
pub fn configured(settings: &Map<String, Value>) -> BTreeMap<String, Remote> {
    let mut remotes = BTreeMap::new();
    for (name, value) in settings {
        let Some((alias, setting)) = split(name) else {
            continue;
        };
        let remote = remotes.entry(alias.to_owned()).or_insert_with(|| Remote {
            alias: alias.to_owned(),
            mode: Mode::Sniff,
            seeds: Vec::new(),
            proxy_address: None,
            skip_unavailable: false,
        });
        let text = value.as_str().unwrap_or_default();
        match setting {
            "seeds" => {
                remote.seeds = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
            }
            "mode" => remote.mode = parse_mode(text).unwrap_or(Mode::Sniff),
            "proxy_address" => {
                remote.proxy_address = Some(text.to_owned()).filter(|t| !t.is_empty());
            }
            _ => remote.skip_unavailable = text == "true",
        }
    }
    remotes
}

/// Refuses settings that configure a remote cluster without an address, as OpenSearch does.
///
/// # Errors
///
/// A 400 naming the first such setting.
pub fn check_enabled(settings: &Map<String, Value>) -> Result<(), OpenSearchError> {
    let remotes = configured(settings);
    for name in settings.keys() {
        let Some((alias, setting)) = split(name) else {
            continue;
        };
        let enabled = remotes.get(alias).is_some_and(Remote::is_enabled);
        if !enabled && !matches!(setting, "seeds" | "proxy_address" | "mode") {
            return Err(OpenSearchError::illegal_argument(format!(
                "Cannot configure setting [{name}] if remote cluster is not enabled."
            )));
        }
    }
    Ok(())
}

/// Asks each address of `remote` in turn until a node of a formed cluster answers: the number that did, up to
/// [`MAX_CONNECTIONS`].
async fn probe(cluster: &Cluster, remote: &Remote) -> usize {
    let mut answered = 0;
    for addr in remote.addresses() {
        let hello = cluster
            .client
            .post_json::<_, crate::cluster::discovery::Hello>(
                &addr,
                "/_cluster_internal/hello",
                &(),
                PROBE,
            )
            .await;
        if hello.is_ok_and(|hello| hello.formed) {
            answered += 1;
            if answered == MAX_CONNECTIONS {
                break;
            }
        }
    }
    answered
}

/// One remote's `_remote/info` entry, with `connected` nodes of it answering.
#[must_use]
pub fn entry(remote: &Remote, connected: usize) -> Value {
    let mut out = json!({"connected": connected > 0});
    match remote.mode {
        Mode::Sniff => {
            out["mode"] = json!("sniff");
            out["seeds"] = json!(remote.seeds);
            out["num_nodes_connected"] = json!(connected);
            out["max_connections_per_cluster"] = json!(MAX_CONNECTIONS);
        }
        Mode::Proxy => {
            out["mode"] = json!("proxy");
            out["proxy_address"] = json!(remote.proxy_address.clone().unwrap_or_default());
            out["server_name"] = json!("");
            out["num_proxy_sockets_connected"] = json!(u8::from(connected > 0));
            out["max_proxy_socket_connections"] = json!(MAX_PROXY_SOCKETS);
        }
    }
    out["initial_connect_timeout"] = json!("30s");
    out["skip_unavailable"] = json!(remote.skip_unavailable);
    out
}

/// Handles `GET /_remote/info`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_remote/info",
    responses((status = 200, description = "Each remote cluster and whether it answers.", content_type = "application/json"))
)]
pub async fn info(
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let remotes = configured(&node.settings.flat());
    let mut out = Map::new();
    for remote in remotes.values().filter(|remote| remote.is_enabled()) {
        // A node outside a cluster has no transport to reach another cluster with.
        let connected = match &cluster {
            Some(cluster) => probe(cluster, remote).await,
            None => 0,
        };
        out.insert(remote.alias.clone(), entry(remote, connected));
    }
    Ok(render::json(&Value::Object(out), pretty))
}

#[cfg(test)]
mod tests;
