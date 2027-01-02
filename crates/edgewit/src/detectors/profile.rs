//! How a detector is: the `_profile` of it or of one of its entities. The cluster manager answers, which has the models.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_detector::{
    Refusal,
    definition::{Definition, FEWEST_ROWS, Purpose},
    entity::Entity,
    model::{bytes, model_id, progress},
    search,
};
use serde_json::{Map, Value, json};

use super::{
    Detectors, Params, Who,
    access::Access,
    checked, held,
    live::{Shown, Watch},
    parse,
    store::{self, Entry},
    user,
};
use crate::{error::OpenSearchError, params, render, state::AppState};

/// How many models a profile lists, as in OpenSearch.
const MOST_MODELS: usize = 100;

pub(crate) const PARAMS: &[&str] = &["_all", "entity"];

/// What a forecaster's profile can have.
const PARTS: [&str; 9] = [
    "state",
    "error",
    "coordinating_node",
    "total_size_in_bytes",
    "models",
    "init_progress",
    "total_entities",
    "active_entities",
    "forecast_task",
];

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
    let types = if all { "_all" } else { types.as_str() };
    let shown = of(&state, Purpose::Detect, caller, (&id, types, &body)).await?;
    Ok(render::json(&shown, pretty))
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

/// The parts `types` of the profile of the one `id` of this `purpose`, or of the entity in the body. `_all` are all.
pub(crate) async fn of(
    state: &AppState,
    purpose: Purpose,
    caller: Who,
    (id, types, body): (&str, &str, &Bytes),
) -> Result<Value, OpenSearchError> {
    let all = types == "_all";
    let stored = store::read(&state.node, purpose).await?;
    let entry = stored.get(id)?;
    let detector = entry.definition()?;
    let entity = if body.is_empty() {
        Value::Null
    } else {
        parse(body)?["entity"].take()
    };
    let entity = (!entity.is_null()).then(|| Entity::parse(&detector.categories, &entity));
    let entity = entity.transpose()?;
    let watch = held(&Detectors::of(&state.node, purpose).watches)
        .get(id)
        .cloned();
    let about = Of {
        id,
        node: &state.node.id,
        detector: &detector,
        entry,
    };
    let is_forecaster = purpose == Purpose::Forecast;
    if let Some(entity) = entity {
        if is_forecaster && entry.on_since().is_none() {
            return Ok(json!({}));
        }
        let shown = match watch {
            Some(watch) => about.entity(&*watch.lock().await, &entity),
            None => about.entity(&Watch::default(), &entity),
        };
        return Ok(shown);
    }
    let mut shown = match watch {
        Some(watch) => about.show(&*watch.lock().await),
        None => about.show(&Watch::default()),
    };
    if detector.is_parted()
        && entry.on_since().is_some()
        && (all || types.contains("total_entities"))
    {
        let user = user(&state.node, caller)?;
        let access = Access::to(purpose, (&state.engine, &state.node), user)?;
        let answer = access
            .search(&detector, &search::count_entities(&detector))
            .await;
        let answer = answer?;
        shown.insert(
            "total_entities".into(),
            json!(search::entities_counted(&answer)),
        );
    }
    if all && is_forecaster && entry.on_since().is_none() {
        shown.remove("state");
    }
    if !all {
        let types: Vec<&str> = types.split(',').collect();
        if is_forecaster && !types.iter().any(|name| PARTS.contains(name)) {
            let reason = "profiles to collect are missing or invalid";
            return Err(Refusal::status(400, reason).into());
        }
        shown.retain(|name, _| types.contains(&name.as_str()));
    }
    Ok(Value::Object(shown))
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
            let (name, render) = (self.detector.purpose.task(), task.render(self.id));
            put(
                name,
                match self.detector.purpose {
                    Purpose::Detect => json!({name: render}),
                    Purpose::Forecast => json!({name: render, "task_id": task.id}),
                },
            );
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
