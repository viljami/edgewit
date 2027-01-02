//! How many detectors there are and what they did. The cluster manager answers, which has their models.

use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_detector::{definition::Purpose, model::model_id};
use serde_json::{Map, Value, json};

use super::{
    Params,
    access::Access,
    checked, held,
    store::{self, Stored},
};
use crate::{error::OpenSearchError, render, state::AppState};

/// What the detectors of this node did since it started.
#[derive(Debug, Default)]
pub struct Counts {
    /// How often one looked at new documents, and failed; and the same for those with categories.
    pub looks: AtomicU64,
    pub failures: AtomicU64,
    pub parted_looks: AtomicU64,
    pub parted_failures: AtomicU64,
    /// How often one looked at old documents, failed, and was stopped.
    pub past: AtomicU64,
    pub past_failures: AtomicU64,
    pub past_stopped: AtomicU64,
    /// Models that could not be read.
    pub damaged: AtomicU64,
}

impl Counts {
    /// Notes that one looked at new documents, which may have failed.
    pub fn looked(&self, is_parted: bool, has_failed: bool) {
        let add = |count: &AtomicU64, is: bool| count.fetch_add(is.into(), Ordering::Relaxed);
        add(&self.looks, true);
        add(&self.parted_looks, is_parted);
        add(&self.failures, has_failed);
        add(&self.parted_failures, has_failed && is_parted);
    }
}

/// Handles `GET /_plugins/_anomaly_detection/stats`: how many detectors there are and what they did.
///
/// # Errors
///
/// The detectors cannot be read.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/stats",
    responses((status = 200, description = "The numbers of the cluster, and those of the node that runs the detectors."))
)]
pub async fn stats(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let shown = shown(&state, Purpose::Detect, (&uri, None, "_all")).await?;
    Ok(render::json(&shown, pretty))
}

/// Handles `GET /_plugins/_anomaly_detection/stats/{stats}`: only these numbers.
///
/// # Errors
///
/// 400 for a number that there is not.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/stats/{stats}",
    params(("stats" = String, Path, description = "The names of the numbers, separated by commas.")),
    responses(
        (status = 200, description = "The numbers."),
        (status = 400, description = "There is no such number.")
    )
)]
pub async fn stats_part(
    State(state): State<AppState>,
    Path(names): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let shown = shown(&state, Purpose::Detect, (&uri, None, &names)).await?;
    Ok(render::json(&shown, pretty))
}

/// Handles `GET /_plugins/_anomaly_detection/{nodeId}/stats`: of the nodes, only the numbers of this one.
///
/// # Errors
///
/// The detectors cannot be read.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/{nodeId}/stats",
    params(("nodeId" = String, Path, description = "The id of a node, or several with commas.")),
    responses((status = 200, description = "The numbers of the cluster and of the node."))
)]
pub async fn stats_of(
    state: State<AppState>,
    Path(node): Path<String>,
    uri: Uri,
    query: Params,
) -> Result<Response, Response> {
    stats_part_of(state, Path((node, "_all".into())), uri, query).await
}

/// Handles `GET /_plugins/_anomaly_detection/{nodeId}/stats/{stats}`: only these numbers.
///
/// # Errors
///
/// 400 for a number that there is not.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/{nodeId}/stats/{stats}",
    params(
        ("nodeId" = String, Path, description = "The id of a node, or several with commas."),
        ("stats" = String, Path, description = "The names of the numbers, separated by commas.")
    ),
    responses(
        (status = 200, description = "The numbers."),
        (status = 400, description = "There is no such number.")
    )
)]
pub async fn stats_part_of(
    State(state): State<AppState>,
    Path((node, names)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let shown = shown(&state, Purpose::Detect, (&uri, Some(&node), &names)).await?;
    Ok(render::json(&shown, pretty))
}

/// The numbers with these `names`, separated by commas, of those of this `purpose`, as a request for `uri` shows them.
/// Of the nodes, only the one `asked` for, when there is one.
pub(crate) async fn shown(
    state: &AppState,
    purpose: Purpose,
    (uri, asked, names): (&Uri, Option<&str>, &str),
) -> Result<Value, OpenSearchError> {
    let stored = store::read(&state.node, purpose).await?;
    let access = Access::to(purpose, (&state.engine, &state.node), None)?;
    let mut cluster = of_cluster(&access, &stored).await;
    let mut node = of_node(&access, &stored).await;
    let names: Vec<&str> = names.split(',').collect();
    if !names.contains(&"_all") {
        let is_known = |name: &&&str| cluster.contains_key(**name) || node.contains_key(**name);
        let unknown: Vec<&str> = names
            .iter()
            .filter(|name| !is_known(name))
            .copied()
            .collect();
        if !unknown.is_empty() {
            let reason = format!(
                "request [{}] contains unrecognized stat: [{}]",
                uri.path(),
                unknown.join(", ")
            );
            return Err(OpenSearchError::illegal_argument(reason));
        }
        cluster.retain(|name, _| names.contains(&name.as_str()));
        node.retain(|name, _| names.contains(&name.as_str()));
    }
    let id = state.node.id.as_str();
    let is_asked = asked.is_none_or(|asked| {
        asked
            .split(',')
            .any(|asked| ["_all", "_local", id].contains(&asked))
    });
    let nodes = if is_asked {
        json!({id: node})
    } else {
        json!({})
    };
    cluster.insert("nodes".into(), nodes);
    Ok(Value::Object(cluster))
}

/// The numbers of the cluster.
async fn of_cluster(access: &Access, stored: &Stored) -> Map<String, Value> {
    let purpose = access.purpose;
    let noun = purpose.noun();
    let parted = stored.detectors.values().filter(|entry| entry.is_parted());
    let (all, parted) = (stored.detectors.len(), parted.count());
    let mut cluster = Map::new();
    let mut put = |name: String, value: Value| cluster.insert(name, value);
    put(format!("{noun}_count"), json!(all));
    put(format!("hc_{noun}_count"), json!(parted));
    put(format!("single_stream_{noun}_count"), json!(all - parted));
    // OpenSearch has indices for what is in a file here.
    let kept = if all == 0 { "non-existent" } else { "green" };
    let (in_file, results, models) = match purpose {
        Purpose::Detect => (
            [
                "anomaly_detectors_index",
                "anomaly_detection_job_index",
                "anomaly_detection_state",
            ],
            "anomaly_results_index",
            "models_checkpoint_index",
        ),
        Purpose::Forecast => (
            [
                "forecast_config_index",
                "anomaly_detection_job_index",
                "forecast_state_index",
            ],
            "forecast_results_index",
            "forecast_models_checkpoint_index",
        ),
    };
    for name in in_file {
        put(format!("{name}_status"), json!(kept));
    }
    let results_index = format!("{}*", purpose.results().0);
    put(
        format!("{results}_status"),
        health(access, &results_index).await,
    );
    put(
        format!("{models}_status"),
        health(access, purpose.models()).await,
    );
    cluster
}

/// The health of `index`.
async fn health(access: &Access, index: &str) -> Value {
    if access
        .engine
        .catalog()
        .resolve(index)
        .unwrap_or_default()
        .is_empty()
    {
        return json!("non-existent");
    }
    let path = format!("/_cluster/health/{index}?expand_wildcards=open,hidden");
    let answer = access.own(Method::GET, &path, None).await;
    answer.map_or(Value::Null, |mut answer| answer["status"].take())
}

/// The numbers of this node.
async fn of_node(access: &Access, stored: &Stored) -> Map<String, Value> {
    let detectors = access.detectors();
    let kind = match access.purpose {
        Purpose::Detect => "trcf",
        Purpose::Forecast => "rcf_caster",
    };
    let watches = held(&detectors.watches).clone();
    let mut models = Vec::new();
    for (id, watch) in watches {
        let watch = watch.lock().await;
        models.extend(watch.models().map(|model| {
            let mut shown = json!({
                "model_type": kind,
                "model_id": model_id(&id, model.entity),
                "last_used_time": model.used,
                "last_checkpoint_time": model.kept,
            });
            if let Some(entity) = model.entity {
                shown["entity"] = entity.render();
            }
            shown
        }));
    }
    let counts = &detectors.counts;
    let read = |count: &AtomicU64| json!(count.load(Ordering::Relaxed));
    let mut node = json!({"model_count": models.len(), "models": models});
    let mut put = |name: &str, value: Value| node[name] = value;
    match access.purpose {
        Purpose::Detect => {
            let running = stored.detectors.values().filter(|entry| entry.looks_back());
            put("ad_execute_request_count", read(&counts.looks));
            put("ad_execute_failure_count", read(&counts.failures));
            put("ad_hc_execute_request_count", read(&counts.parted_looks));
            put("ad_hc_execute_failure_count", read(&counts.parted_failures));
            put("ad_executing_batch_task_count", json!(running.count()));
            put("ad_total_batch_task_execution_count", read(&counts.past));
            put("ad_batch_task_failure_count", read(&counts.past_failures));
            put("ad_canceled_batch_task_count", read(&counts.past_stopped));
            put("ad_model_corruption_count", read(&counts.damaged));
        }
        Purpose::Forecast => {
            put("forecast_execute_request_count", read(&counts.looks));
            put("forecast_execute_failure_count", read(&counts.failures));
            put(
                "forecast_hc_execute_request_count",
                read(&counts.parted_looks),
            );
            put(
                "forecast_hc_execute_failure_count",
                read(&counts.parted_failures),
            );
            put("forecast_model_corruption_count", read(&counts.damaged));
        }
    }
    match node {
        Value::Object(node) => node,
        _ => Map::new(),
    }
}
