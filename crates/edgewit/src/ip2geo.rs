//! `_plugins/geospatial/ip2geo/datasource` (ADR 0441): databases of places by IP address, which the processor `ip2geo` uses
//! and which the cluster fetches again every few days. Here is the API; [`fetch`] reads manifests and databases, [`store`]
//! has the indices with them, [`job`] fills these, and [`places`] answers the processors.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/ip2geo/>

pub mod database;
mod fetch;
pub mod job;
pub(crate) mod places;
pub mod settings;
mod store;

use self::database::{Datasource, Schedule, State as Condition};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    aggs::zone::Zone,
    error::{ErrorKind, IndexError},
    ingest::processor::wrong_datasource_name as wrong_name,
    java_time::Pattern,
    json_tree,
    search::now,
    suggest,
};
use serde_json::{Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use self::store::Sources;
use crate::{documented, error::OpenSearchError, params, render, state::AppState};

type Params = Vec<(String, String)>;

/// What a request for a datasource that cannot be there is told.
const MISSING: &str = "no such datasource exist";

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::GET], routes!(get_all)))
        .routes(documented(
            &[Method::PUT, Method::GET, Method::DELETE],
            routes!(create, get, delete),
        ))
        .routes(documented(&[Method::PUT], routes!(change)))
}

/// The body of a request.
#[derive(Debug, Default, PartialEq, Eq)]
struct Given {
    endpoint: Option<String>,
    days: Option<i64>,
}

impl Given {
    /// Reads `body` as OpenSearch's parser `parser` does.
    fn read(parser: &str, body: &[u8]) -> Result<Self, IndexError> {
        let mut given = Self::default();
        if body.is_empty() {
            return Ok(given);
        }
        let node = json_tree::parse(&String::from_utf8_lossy(body)).map_err(IndexError::parse)?;
        let Some(fields) = node.fields() else {
            let what = format!("Expected START_OBJECT but was: {}", node.token());
            return Err(IndexError::x_content(node.pos, parser, &what, None));
        };
        let known = ["endpoint", "update_interval_in_days"];
        for field in fields {
            let value = &field.value;
            let name = field.name.as_str();
            let wrong = || {
                let what = format!("{name} doesn't support values of type: {}", value.token());
                IndexError::x_content(value.pos, parser, &what, None)
            };
            match name {
                "endpoint" => given.endpoint = Some(value.as_str().ok_or_else(wrong)?.to_owned()),
                "update_interval_in_days" => {
                    let days = match value.to_value() {
                        Value::Number(days) => days.as_i64(),
                        Value::String(days) => days.parse().ok(),
                        _ => return Err(wrong()),
                    };
                    let what = format!("failed to parse field [{name}]");
                    let unread = || IndexError::x_content(value.pos, parser, &what, None);
                    given.days = Some(days.ok_or_else(unread)?);
                }
                _ => return Err(suggest::unknown_among(parser, field, &known)),
            }
        }
        Ok(given)
    }
}

/// Refuses a request when something is `wrong` with it.
fn valid(wrong: &[String]) -> Result<(), IndexError> {
    if wrong.is_empty() {
        return Ok(());
    }
    let listed = wrong.iter().enumerate();
    let listed: Vec<String> = listed
        .map(|(at, wrong)| format!("{}: {wrong};", at + 1))
        .collect();
    let listed = listed.concat();
    Err(IndexError::of(
        ErrorKind::ActionRequestValidationException,
        format!("Validation Failed: {listed}"),
    ))
}

fn wrong_days(days: Option<i64>) -> Option<String> {
    let wrong = "Update interval should be equal to or larger than 1 day";
    days.filter(|days| *days < 1).map(|_| wrong.to_owned())
}

fn refused(kind: &'static str, reason: impl Into<String>) -> OpenSearchError {
    OpenSearchError::plugin(StatusCode::BAD_REQUEST, kind, reason.into())
}

fn missing() -> OpenSearchError {
    let kind = "resource_not_found_exception";
    OpenSearchError::plugin(StatusCode::NOT_FOUND, kind, MISSING.to_owned())
}

/// Why a database that is valid for `valid` days cannot be read every `days`.
fn too_seldom(days: i64, valid: Option<i64>) -> Option<String> {
    let valid = valid.filter(|valid| days >= *valid)?;
    Some(format!(
        "updateInterval {days} should be smaller than {valid}"
    ))
}

/// `millis` since 1970 as a date.
fn written(millis: i64) -> String {
    let pattern = Pattern::new("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'");
    let written = pattern.map(|pattern| pattern.format(millis, &Zone::UTC));
    written.unwrap_or_default()
}

fn acknowledged(pretty: bool) -> Response {
    render::json(&json!({"acknowledged": true}), pretty)
}

/// Whether a processor in `value`, of a pipeline, uses the datasource `name`.
fn uses(value: &Value, name: &str) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(kind, inner)| {
            kind == "ip2geo" && inner["datasource"] == name || uses(inner, name)
        }),
        Value::Array(values) => values.iter().any(|value| uses(value, name)),
        _ => false,
    }
}

/// Handles `PUT /_plugins/geospatial/ip2geo/datasource/{name}`: a new datasource, whose database is then read in the
/// background.
///
/// # Errors
///
/// 400 for a wrong name or interval, an endpoint that has no manifest or may not be read, and a name that is taken.
#[utoipa::path(
    put,
    path = "/_plugins/geospatial/ip2geo/datasource/{name}",
    params(("name" = String, Path, description = "The name of the datasource.")),
    responses(
        (status = 200, description = "The datasource is kept, and its database will be read."),
        (status = 400, description = "The name, the interval or the endpoint cannot be used.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    made(&state, name, &body).await?;
    Ok(acknowledged(pretty))
}

async fn made(state: &AppState, name: String, body: &[u8]) -> Result<(), OpenSearchError> {
    let settings = &state.node.settings;
    let given = Given::read("put_datasource", body)?;
    let endpoint = given.endpoint;
    let endpoint = endpoint.unwrap_or_else(|| settings.value(settings::ENDPOINT));
    let days = given.days;
    let days = days.unwrap_or_else(|| settings::number(settings, settings::INTERVAL));
    fetch::check(settings, &endpoint).await?;
    let mut wrong = wrong_name(&name);
    wrong.extend(wrong_days(Some(days)));
    valid(&wrong)?;
    let manifest = manifest(state, &endpoint).await?;
    if let Some(why) = too_seldom(days, manifest.valid_for_in_days) {
        return Err(OpenSearchError::illegal_argument(why));
    }
    let source = Datasource::new(name, endpoint, days, now());
    if !Sources::of(&state.node)?.create(&source).await? {
        let why = format!("datasource [{}] already exists", source.name);
        return Err(refused("resource_already_exists_exception", why));
    }
    state.node.datasources.notify_one();
    Ok(())
}

/// The manifest at `endpoint`, whose database has an address.
async fn manifest(state: &AppState, endpoint: &str) -> Result<database::Manifest, OpenSearchError> {
    let manifest = fetch::manifest(&state.node.settings, endpoint).await;
    let manifest = manifest.map_err(|why| {
        OpenSearchError::illegal_argument(format!(
            "Error occurred while reading a file from {endpoint}: {why}"
        ))
    })?;
    fetch::check_database(&manifest.url)?;
    Ok(manifest)
}

/// Handles `GET /_plugins/geospatial/ip2geo/datasource`: every datasource.
///
/// # Errors
///
/// 400 for a parameter it does not have.
#[utoipa::path(
    get,
    path = "/_plugins/geospatial/ip2geo/datasource",
    responses((status = 200, description = "The datasources, with what is known of their databases."))
)]
pub async fn get_all(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    shown(&state, &uri, &query, "_all").await
}

/// Handles `GET /_plugins/geospatial/ip2geo/datasource/{name}`: the datasources with these names. One that is not there is
/// left out.
///
/// # Errors
///
/// 400 for a parameter it does not have.
#[utoipa::path(
    get,
    path = "/_plugins/geospatial/ip2geo/datasource/{name}",
    params(("name" = String, Path, description = "Names of datasources, with commas between them, or `_all`.")),
    responses((status = 200, description = "The datasources, with what is known of their databases."))
)]
pub async fn get(
    State(state): State<AppState>,
    Path(names): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    shown(&state, &uri, &query, &names).await
}

async fn shown(
    state: &AppState,
    uri: &Uri,
    query: &Params,
    names: &str,
) -> Result<Response, Response> {
    params::check(uri, query, &[])?;
    let pretty = render::is_pretty(query)?;
    let sources = Sources::of(&state.node).map_err(OpenSearchError::from)?;
    let found = if names == "_all" {
        sources.all().await
    } else {
        let names: Vec<&str> = names.split(',').filter(|name| !name.is_empty()).collect();
        sources.named(&names).await
    };
    let now = now();
    let found = found.map_err(OpenSearchError::from)?;
    let shown: Vec<Value> = found.iter().map(|kept| kept.source.shown(now)).collect();
    Ok(render::json(&json!({"datasources": shown}), pretty))
}

/// Handles `PUT /_plugins/geospatial/ip2geo/datasource/{name}/_settings`: changes the endpoint or the interval of a
/// datasource.
///
/// # Errors
///
/// 400 for an endpoint or an interval that cannot be used, and 404 for a datasource that is not there.
#[utoipa::path(
    put,
    path = "/_plugins/geospatial/ip2geo/datasource/{name}/_settings",
    params(("name" = String, Path, description = "The name of the datasource.")),
    responses(
        (status = 200, description = "The datasource is changed. Its database is read again when its time comes."),
        (status = 400, description = "The endpoint or the interval cannot be used."),
        (status = 404, description = "No such datasource.")
    )
)]
pub async fn change(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    changed(&state, &name, &body).await?;
    Ok(acknowledged(pretty))
}

async fn changed(state: &AppState, name: &str, body: &[u8]) -> Result<(), OpenSearchError> {
    let settings = &state.node.settings;
    let given = Given::read("update_datasource", body)?;
    if let Some(endpoint) = &given.endpoint {
        fetch::check(settings, endpoint).await?;
    }
    let mut wrong = Vec::new();
    if !wrong_name(name).is_empty() {
        wrong.push(MISSING.to_owned());
    }
    if given == Given::default() {
        wrong.push("no values to update".to_owned());
    }
    wrong.extend(wrong_days(given.days));
    valid(&wrong)?;
    let manifest = match &given.endpoint {
        Some(endpoint) => Some(manifest(state, endpoint).await?),
        None => None,
    };
    let sources = Sources::of(&state.node)?;
    let mut kept = sources.one(name).await?.ok_or_else(missing)?;
    let source = &mut kept.source;
    if source.state != Condition::Available {
        let why = "data source is not in an [AVAILABLE] state";
        return Err(OpenSearchError::illegal_argument(why));
    }
    let mut valid_for = source.database.valid_for_in_days;
    let endpoint = given.endpoint.filter(|given| *given != source.endpoint);
    if let (Some(endpoint), Some(manifest)) = (endpoint, manifest) {
        let fields = fetch::database(settings, &manifest, |table| Ok(table.fields().to_vec()));
        let fields = fields.await.map_err(OpenSearchError::illegal_argument)?;
        source
            .check(&fields)
            .map_err(|why| refused("incompatible_datasource_exception", why))?;
        source.endpoint = endpoint;
        valid_for = manifest.valid_for_in_days;
    }
    let days = given.days.unwrap_or_else(|| source.user_schedule.days());
    if let Some(why) = too_seldom(days, valid_for) {
        return Err(refused("invalid_parameter_exception", why));
    }
    if given.days.is_some() {
        let now = now();
        let next = Schedule::new(now, days).next(now);
        if let Some(end) = source.expires_at().filter(|end| next > *end) {
            let end = written(end);
            let why = format!("datasource will expire at {end} with the update interval");
            return Err(OpenSearchError::illegal_argument(why));
        }
        source.reschedule(days, now);
    }
    Ok(sources.replace(&mut kept).await?)
}

/// Handles `DELETE /_plugins/geospatial/ip2geo/datasource/{name}`: removes a datasource with its database.
///
/// # Errors
///
/// 404 for a datasource that is not there, and 400 for one that a pipeline uses.
#[utoipa::path(
    delete,
    path = "/_plugins/geospatial/ip2geo/datasource/{name}",
    params(("name" = String, Path, description = "The name of the datasource.")),
    responses(
        (status = 200, description = "The datasource is gone."),
        (status = 400, description = "A pipeline uses it."),
        (status = 404, description = "No such datasource.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    removed(&state, &name).await?;
    Ok(acknowledged(pretty))
}

async fn removed(state: &AppState, name: &str) -> Result<(), OpenSearchError> {
    if !wrong_name(name).is_empty() {
        valid(&[MISSING.to_owned()])?;
    }
    let sources = Sources::of(&state.node)?;
    let kept = sources.one(name).await?.ok_or_else(missing)?;
    let pipelines = state.node.pipelines.get(None)?;
    if pipelines.iter().any(|(_, pipeline)| uses(pipeline, name)) {
        let why = "datasource is being used by one of processors";
        return Err(refused("resource_in_use_exception", why));
    }
    let indices: Vec<String> = kept.source.indices.into_iter().collect();
    Ok(sources.remove(name, &indices).await?)
}

#[cfg(test)]
mod tests;
