//! How the detectors are: the `_profile` of one or of one of its entities, and the `stats` of all. The cluster manager
//! answers, which has their models.

use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_detector::{
    definition::{Definition, FEWEST_ROWS},
    entity::Entity,
    model::{bytes, model_id, progress},
    result::ALIAS,
    search,
};
use serde_json::{Map, Value, json};

use super::{
    Params, Who,
    access::{Access, MODELS},
    checked, held,
    live::{Shown, Watch},
    parse,
    store::{self, Entry, Stored},
    user,
};
use crate::{error::OpenSearchError, params, render, state::AppState};

/// How many models a profile lists, as in OpenSearch.
const MOST_MODELS: usize = 100;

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

const PARAMS: &[&str] = &["_all", "entity"];

/// Handles `GET /_plugins/_anomaly_detection/detectors/{id}/_profile`: the state of a detector and why it failed, with
/// `_all=true` also its models, how much it still has to learn and its look at old documents. With an `entity` in the
/// body, that of the entity.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/detectors/{id}/_profile",
    params(
        ("id" = String, Path, description = "The detector."),
        ("_all" = Option<bool>, Query, description = "Whether to show everything.")
    ),
    responses(
        (status = 200, description = "How it is."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn profile(
    state: State<AppState>,
    caller: Who,
    Path(id): Path<String>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    profile_part(
        state,
        caller,
        Path((id, "state,error".into())),
        uri,
        query,
        body,
    )
    .await
}

/// Handles `POST /_plugins/_anomaly_detection/detectors/{id}/_profile`: that of `GET`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/{id}/_profile",
    params(
        ("id" = String, Path, description = "The detector."),
        ("_all" = Option<bool>, Query, description = "Whether to show everything.")
    ),
    responses(
        (status = 200, description = "How it is."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn profile_post(
    state: State<AppState>,
    caller: Who,
    id: Path<String>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    profile(state, caller, id, uri, query, body).await
}

/// Handles `GET /_plugins/_anomaly_detection/detectors/{id}/_profile/{types}`: only these parts of the profile, such as
/// `models,init_progress`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/detectors/{id}/_profile/{types}",
    params(
        ("id" = String, Path, description = "The detector."),
        ("types" = String, Path, description = "The parts, separated by commas.")
    ),
    responses(
        (status = 200, description = "How it is."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn profile_part(
    State(state): State<AppState>,
    caller: Who,
    Path((id, types)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, PARAMS)?;
    let all = params::boolean(&query, "_all")? == Some(true);
    let stored = store::read(&state.node).await?;
    let entry = stored.get(&id).map_err(OpenSearchError::from)?;
    let detector = entry.definition().map_err(OpenSearchError::from)?;
    let entity = if body.is_empty() {
        Value::Null
    } else {
        parse(&body)?["entity"].take()
    };
    let entity = (!entity.is_null()).then(|| Entity::parse(&detector.categories, &entity));
    let entity = entity.transpose().map_err(OpenSearchError::from)?;
    let watch = held(&state.node.detectors.watches).get(&id).cloned();
    let of = Of {
        id: &id,
        node: &state.node.id,
        detector: &detector,
        entry,
    };
    if let Some(entity) = entity {
        let shown = match watch {
            Some(watch) => of.entity(&*watch.lock().await, &entity),
            None => of.entity(&Watch::default(), &entity),
        };
        return Ok(render::json(&shown, pretty));
    }
    let mut shown = match watch {
        Some(watch) => of.show(&*watch.lock().await),
        None => of.show(&Watch::default()),
    };
    if detector.is_parted()
        && entry.on_since().is_some()
        && (all || types.contains("total_entities"))
    {
        let user = user(&state.node, caller)?;
        let access = Access::of(&state.engine, &state.node, user).map_err(OpenSearchError::from)?;
        let answer = access
            .search(&detector, &search::count_entities(&detector))
            .await;
        let answer = answer.map_err(OpenSearchError::from)?;
        shown.insert(
            "total_entities".into(),
            json!(search::entities_counted(&answer)),
        );
    }
    if !all {
        let types: Vec<&str> = types.split(',').collect();
        shown.retain(|name, _| types.contains(&name.as_str()));
    }
    Ok(render::json(&Value::Object(shown), pretty))
}

/// Handles `POST /_plugins/_anomaly_detection/detectors/{id}/_profile/{types}`: that of `GET`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/{id}/_profile/{types}",
    params(
        ("id" = String, Path, description = "The detector."),
        ("types" = String, Path, description = "The parts, separated by commas.")
    ),
    responses(
        (status = 200, description = "How it is."),
        (status = 404, description = "No such detector.")
    )
)]
pub async fn profile_part_post(
    state: State<AppState>,
    caller: Who,
    path: Path<(String, String)>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    profile_part(state, caller, path, uri, query, body).await
}

/// The detector whose profile is asked for.
struct Of<'a> {
    id: &'a str,
    node: &'a str,
    detector: &'a Definition,
    entry: &'a Entry,
}

impl Of<'_> {
    fn state(&self, needs: u64) -> &'static str {
        match self.entry.on_since() {
            None => "DISABLED",
            Some(_) if needs == 0 => "RUNNING",
            Some(_) => "INIT",
        }
    }

    fn model(&self, entity: Option<&Entity>) -> Value {
        let mut model = json!({
            "model_id": model_id(self.id, entity),
            "model_size_in_bytes": bytes(self.detector),
            "node_id": self.node,
        });
        if let Some(entity) = entity {
            model["entity"] = entity.render();
        }
        model
    }

    /// Everything of the detector that needs no search, from what it knows.
    fn show(&self, watch: &Watch) -> Map<String, Value> {
        let needs = watch
            .models()
            .map(|model| model.needs)
            .min()
            .unwrap_or(FEWEST_ROWS as u64);
        let mut shown = Map::new();
        let mut put = |name: &str, value: Value| shown.insert(name.to_owned(), value);
        put("state", json!(self.state(needs)));
        if let Some(task) = &self.entry.past {
            put("ad_task", json!({"ad_task": task.render(self.id)}));
        }
        if self.entry.on_since().is_none() {
            return shown;
        }
        if let Some(error) = self
            .entry
            .live
            .as_ref()
            .and_then(|task| task.error.as_ref())
        {
            put("error", json!(error));
        }
        let models = watch
            .models()
            .take(MOST_MODELS)
            .map(|model| self.model(model.entity));
        put("models", models.collect());
        put("coordinating_node", json!(self.node));
        put(
            "total_size_in_bytes",
            json!(watch.len() * bytes(self.detector)),
        );
        put("init_progress", progress(self.detector, needs));
        put("model_count", json!(watch.len()));
        if self.detector.is_parted() {
            let active = watch.models().filter(|model| model.needs == 0).count();
            put("active_entities", json!(active));
        }
        shown
    }

    /// That of one entity.
    fn entity(&self, watch: &Watch, entity: &Entity) -> Value {
        let found = watch.models().find(|model| model.entity == Some(entity));
        let Some(Shown {
            until, used, needs, ..
        }) = found
        else {
            return json!({"is_active": false, "state": self.state(FEWEST_ROWS as u64)});
        };
        json!({
            "is_active": true,
            "last_active_timestamp": used,
            "last_sample_timestamp": until,
            "init_progress": progress(self.detector, needs),
            "model": self.model(Some(entity)),
            "state": self.state(needs),
        })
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
    let (cluster, node) = numbers(&state).await?;
    Ok(render::json(
        &with_node(cluster, &state.node.id, &node),
        pretty,
    ))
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
    let (mut cluster, mut node) = numbers(&state).await?;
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
            return Err(OpenSearchError::illegal_argument(reason).into());
        }
        cluster.retain(|name, _| names.contains(&name.as_str()));
        node.retain(|name, _| names.contains(&name.as_str()));
    }
    Ok(render::json(
        &with_node(cluster, &state.node.id, &node),
        pretty,
    ))
}

fn with_node(mut cluster: Map<String, Value>, id: &str, node: &Map<String, Value>) -> Value {
    cluster.insert("nodes".into(), json!({id: node}));
    Value::Object(cluster)
}

/// The numbers of the cluster and those of this node.
async fn numbers(
    state: &AppState,
) -> Result<(Map<String, Value>, Map<String, Value>), OpenSearchError> {
    let stored = store::read(&state.node).await?;
    let access = Access::of(&state.engine, &state.node, None)?;
    let mut cluster = Map::new();
    let parted = |entry: &&Entry| entry.detector["detector_type"] == "MULTI_ENTITY";
    let with_categories = stored.detectors.values().filter(parted).count();
    let all = stored.detectors.len();
    cluster.insert("detector_count".into(), json!(all));
    cluster.insert("hc_detector_count".into(), json!(with_categories));
    cluster.insert(
        "single_stream_detector_count".into(),
        json!(all - with_categories),
    );
    // OpenSearch has indices for what is in a file here.
    let kept = if all == 0 { "non-existent" } else { "green" };
    for name in ["anomaly_detectors", "anomaly_detection_job"] {
        cluster.insert(format!("{name}_index_status"), json!(kept));
    }
    cluster.insert("anomaly_detection_state_status".into(), json!(kept));
    for (name, index) in [
        ("anomaly_results", format!("{ALIAS}*")),
        ("models_checkpoint", MODELS.into()),
    ] {
        cluster.insert(
            format!("{name}_index_status"),
            health(&access, &index).await,
        );
    }
    Ok((cluster, of_node(state, &stored).await))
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

async fn of_node(state: &AppState, stored: &Stored) -> Map<String, Value> {
    let detectors = &state.node.detectors;
    let watches = held(&detectors.watches).clone();
    let mut models = Vec::new();
    for (id, watch) in watches {
        let watch = watch.lock().await;
        models.extend(watch.models().map(|model| {
            let mut shown = json!({
                "model_type": "trcf",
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
    let running = stored.detectors.values().filter(|entry| entry.looks_back());
    let node = json!({
        "ad_execute_request_count": read(&counts.looks),
        "ad_execute_failure_count": read(&counts.failures),
        "ad_hc_execute_request_count": read(&counts.parted_looks),
        "ad_hc_execute_failure_count": read(&counts.parted_failures),
        "ad_executing_batch_task_count": running.count(),
        "ad_total_batch_task_execution_count": read(&counts.past),
        "ad_batch_task_failure_count": read(&counts.past_failures),
        "ad_canceled_batch_task_count": read(&counts.past_stopped),
        "ad_model_corruption_count": read(&counts.damaged),
        "model_count": models.len(),
        "models": models,
    });
    match node {
        Value::Object(node) => node,
        _ => Map::new(),
    }
}
