//! `POST /_cluster/reroute` (ADR 0060): OpenSearch's allocation commands (`move`, `cancel`, `allocate_replica`,
//! `allocate_stale_primary`, `allocate_empty_primary`), run on the elected cluster manager, which checks them against
//! its state and commits them as one change. `dry_run` checks without committing; `explain` reports each command's
//! decisions and skips one that may not run instead of failing them all. A node outside a cluster checks the
//! commands against its own state and changes nothing: it holds every copy it can.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-reroute/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::Uri,
    response::{IntoResponse, Response},
};
use edgewit_cluster::{
    Command,
    state::{
        explain::Decider,
        reroute::{self, Refused, Reroute},
    },
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
};
use serde_json::{Map, Value, json};

use crate::{cluster::Cluster, error::OpenSearchError, node::Node, params, render};

/// The parameters this route accepts.
const ALLOWED: &[&str] = &[
    "dry_run",
    "explain",
    "retry_failed",
    "metric",
    "cluster_manager_timeout",
    "master_timeout",
    "timeout",
];

/// The parts of the state the answer shows by default: all but the metadata, as OpenSearch.
const METRICS: &str =
    "version,master_node,cluster_manager_node,blocks,nodes,routing_table,routing_nodes";

fn error(err: IndexError) -> Response {
    OpenSearchError::from(err).into_response()
}

/// Handles `POST /_cluster/reroute`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a body that does not parse, or a command that may not run; a 404 for a
/// missing index; a 503 when the cluster cannot commit.
#[utoipa::path(
    post,
    path = "/_cluster/reroute",
    responses((status = 200, description = "The commands ran.", content_type = "application/json"))
)]
pub async fn reroute(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, ALLOWED)?;
    let pretty = render::is_pretty(&query)?;
    let dry_run = params::boolean(&query, "dry_run")?.unwrap_or(false);
    let explain = params::boolean(&query, "explain")?.unwrap_or(false);
    params::boolean(&query, "retry_failed")?;
    let metrics = params::last(&query, "metric").unwrap_or(METRICS).to_owned();
    let commands = parse(&body).map_err(error)?;
    let state = match &cluster {
        Some(cluster) => (*cluster.state()).clone(),
        None => crate::explain::alone(&engine, &node).await?,
    };
    if cluster.is_some() && !commands.is_empty() && !state.all_run(reroute::SINCE) {
        return Err(error(IndexError::illegal_argument(
            "every node must run Edgewit 3.21.0 or later to reroute",
        )));
    }
    let (_, decisions) =
        reroute::run(&state, &commands, explain).map_err(|refused| match refused {
            Refused::IndexNotFound(name) => error(IndexError::not_found(&name)),
            Refused::Illegal(reason) => error(IndexError::illegal_argument(reason)),
        })?;
    if let Some(cluster) = &cluster
        && !dry_run
        && !commands.is_empty()
    {
        cluster
            .propose(Command::Reroute(commands.clone()))
            .await
            .map_err(|reason| error(IndexError::of(ErrorKind::ClusterBlockException, reason)))?;
    }
    let shown = tokio::task::spawn_blocking(move || {
        let metrics: Vec<&str> = metrics.split(',').collect();
        let every = edgewit_core::catalog::with_hidden("_all");
        crate::cluster_state::state(&engine, &node, cluster.as_deref(), &metrics, &every)
    })
    .await
    .unwrap_or_default();
    let mut answer = json!({ "acknowledged": true, "state": shown });
    if explain {
        answer["explanations"] = commands
            .iter()
            .zip(&decisions)
            .map(|(command, decided)| explanation(command, decided))
            .collect();
    }
    Ok(render::json(&answer, pretty))
}

/// The commands a body lists under `commands`; none for an empty body.
fn parse(body: &[u8]) -> Result<Vec<Reroute>, IndexError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Vec::new());
    }
    let value: Value = serde_json::from_slice(body)
        .map_err(|err| IndexError::parse(format!("failed to parse the request body: {err}")))?;
    let Value::Object(fields) = value else {
        return Err(IndexError::parse("request body must be an object"));
    };
    let mut commands = Vec::new();
    for (name, value) in fields {
        if name != "commands" {
            return Err(IndexError::of(
                ErrorKind::XContentParseException,
                format!("[cluster_reroute] unknown field [{name}]"),
            ));
        }
        let Value::Array(items) = value else {
            return Err(IndexError::parse("[commands] must be an array"));
        };
        for item in items {
            let Some((command, params)) = item.as_object().and_then(|item| item.iter().next())
            else {
                return Err(IndexError::parse(
                    "each command must be an object naming one command",
                ));
            };
            commands.push(command_of(command, params)?);
        }
    }
    Ok(commands)
}

/// One command from its name and parameters, as OpenSearch's parsers read them.
fn command_of(name: &str, params: &Value) -> Result<Reroute, IndexError> {
    let fields: &[&str] = match name {
        "move" => &["index", "shard", "from_node", "to_node"],
        "cancel" => &["index", "shard", "node", "allow_primary"],
        "allocate_replica" => &["index", "shard", "node"],
        "allocate_stale_primary" | "allocate_empty_primary" => {
            &["index", "shard", "node", "accept_data_loss"]
        }
        _ => {
            return Err(IndexError::of(
                ErrorKind::XContentParseException,
                format!("[cluster_reroute] unknown allocation command [{name}]"),
            ));
        }
    };
    let Some(given) = params.as_object() else {
        return Err(IndexError::parse(format!(
            "[{name}] command must be an object"
        )));
    };
    if let Some(field) = given.keys().find(|field| !fields.contains(&field.as_str())) {
        return Err(IndexError::parse(format!(
            "[{name}] command does not support field [{field}]"
        )));
    }
    let text = |field: &str| {
        given
            .get(field)
            .and_then(|value| match value {
                Value::String(text) => Some(text.clone()),
                Value::Number(number) => Some(number.to_string()),
                _ => None,
            })
            .ok_or_else(|| {
                IndexError::parse(format!("[{name}] command missing the {field} parameter"))
            })
    };
    let flag = |field: &str| given.get(field).and_then(Value::as_bool).unwrap_or(false);
    let index = text("index")?;
    let shard = text("shard")?
        .parse::<usize>()
        .map_err(|_| IndexError::parse(format!("[{name}] command has an invalid shard")))?;
    Ok(match name {
        "move" => Reroute::Move {
            index,
            shard,
            from: text("from_node")?,
            to: text("to_node")?,
        },
        "cancel" => Reroute::Cancel {
            index,
            shard,
            node: text("node")?,
            allow_primary: flag("allow_primary"),
        },
        "allocate_replica" => Reroute::AllocateReplica {
            index,
            shard,
            node: text("node")?,
        },
        "allocate_stale_primary" => Reroute::AllocateStalePrimary {
            index,
            shard,
            node: text("node")?,
            accept_data_loss: flag("accept_data_loss"),
        },
        _ => Reroute::AllocateEmptyPrimary {
            index,
            shard,
            node: text("node")?,
            accept_data_loss: flag("accept_data_loss"),
        },
    })
}

/// A command's explanation, as OpenSearch's `RerouteExplanation` writes it.
fn explanation(command: &Reroute, decided: &[Decider]) -> Value {
    let mut parameters = Map::new();
    match command {
        Reroute::Move {
            index,
            shard,
            from,
            to,
        } => {
            parameters.insert("index".to_owned(), json!(index));
            parameters.insert("shard".to_owned(), json!(shard));
            parameters.insert("from_node".to_owned(), json!(from));
            parameters.insert("to_node".to_owned(), json!(to));
        }
        Reroute::Cancel {
            index,
            shard,
            node,
            allow_primary,
        } => {
            parameters.insert("index".to_owned(), json!(index));
            parameters.insert("shard".to_owned(), json!(shard));
            parameters.insert("node".to_owned(), json!(node));
            parameters.insert("allow_primary".to_owned(), json!(allow_primary));
        }
        Reroute::AllocateReplica { index, shard, node } => {
            parameters.insert("index".to_owned(), json!(index));
            parameters.insert("shard".to_owned(), json!(shard));
            parameters.insert("node".to_owned(), json!(node));
        }
        Reroute::AllocateStalePrimary {
            index,
            shard,
            node,
            accept_data_loss,
        }
        | Reroute::AllocateEmptyPrimary {
            index,
            shard,
            node,
            accept_data_loss,
        } => {
            parameters.insert("index".to_owned(), json!(index));
            parameters.insert("shard".to_owned(), json!(shard));
            parameters.insert("node".to_owned(), json!(node));
            parameters.insert("accept_data_loss".to_owned(), json!(accept_data_loss));
        }
    }
    let decisions: Vec<Value> = decided
        .iter()
        .map(|decider| {
            json!({
                "decider": decider.name,
                "decision": if decider.yes { "YES" } else { "NO" },
                "explanation": decider.explanation,
            })
        })
        .collect();
    json!({ "command": command.name(), "parameters": parameters, "decisions": decisions })
}

#[cfg(test)]
mod tests;
