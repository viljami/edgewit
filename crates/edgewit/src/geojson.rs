//! `_plugins/geospatial/geojson/_upload` (ADR 0440): the features of a map, such as the districts of a city, become the
//! documents of an index, with their shapes in one field and their properties in others. [`content`] reads the body, and
//! [`counts`] keeps what `_upload/stats` tells.
//! <https://docs.opensearch.org/3.10/dashboards/visualize/geojson-regionmaps/>

mod content;
pub mod counts;
pub mod settings;

use axum::{
    Extension,
    body::Bytes,
    extract::{Query, State},
    http::{Extensions, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    error::IndexError,
    id,
    ingest::{Pipeline, document::Document, processor::Env, timestamp},
};
use serde_json::{Map, Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use self::{
    content::{Content, Feature, Limits},
    counts::Upload,
};
use crate::{
    documented,
    error::OpenSearchError,
    error_trace,
    internal::{self, Failed},
    params, render,
    security::Caller,
    state::AppState,
};

type Params = Vec<(String, String)>;

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::POST, Method::PUT],
            routes!(create, add),
        ))
        .routes(documented(&[Method::GET], routes!(stats)))
}

/// The lines of a `_bulk` body for a feature, or what is told of a feature that is no document.
type Line = Result<String, Value>;

/// Turns features into documents like the processor `geojson-feature` of a pipeline.
struct Converter {
    pipeline: Pipeline,
    index: String,
    at: String,
}

impl Converter {
    fn new(state: &AppState, content: &Content) -> Result<Self, IndexError> {
        let body = json!({"processors": [{"geojson-feature": {"field": content.field}}]});
        Ok(Self {
            pipeline: state.node.pipelines.parse("", &body)?,
            index: content.index.clone(),
            at: timestamp(),
        })
    }

    fn line(&self, feature: Feature) -> Line {
        let names = [
            ("_index", Some(self.index.clone())),
            ("_id", feature.id.clone()),
        ];
        let mut document = Document::new(feature.source, &names, self.at.clone());
        let ran = self
            .pipeline
            .run("", &mut document, &mut Env::new(&|_| None));
        if let Err(IndexError { reason, .. }) = ran {
            let message = format!(
                "IngestProcessorException[java.lang.IllegalArgumentException: {reason}]; nested: IllegalArgumentException[{reason}];"
            );
            return Err(json!({"id": feature.id, "status": 400, "message": message}));
        }
        // A property may have one of these names.
        let mut action = Map::new();
        for (name, key) in [
            ("_index", "_index"),
            ("_id", "_id"),
            ("_routing", "routing"),
        ] {
            if let Some(value) = document.take_metadata(name) {
                action.insert(key.to_owned(), value.into());
            }
        }
        let source = Value::Object(document.into_ctx());
        Ok(format!("{}\n{source}\n", json!({"index": action})))
    }
}

/// What became of each document, in their order.
fn failures(lines: &[Line], answer: &Value) -> Vec<Value> {
    let mut items = answer["items"].as_array().into_iter().flatten();
    let failed = lines.iter().filter_map(|line| {
        if let Err(told) = line {
            return Some(told.clone());
        }
        let item = &items.next()?["index"];
        let error = item["error"].as_object()?;
        let message = error_trace::line(error);
        Some(json!({"id": item["_id"], "status": item["status"], "message": message}))
    });
    failed.collect()
}

/// Writes the features of `body`; into a new index only when `must_be_new`.
async fn upload(
    state: &AppState,
    caller: Option<&Extension<Caller>>,
    body: &[u8],
    must_be_new: bool,
) -> Result<Value, Response> {
    let content = Content::read(body, Limits::of(&state.node.settings))?;
    let is_there = state.engine.catalog().get(&content.index).is_some();
    if is_there && must_be_new {
        let kind = "resource_already_exists_exception";
        return Err(OpenSearchError::plugin(StatusCode::BAD_REQUEST, kind, content.index).into());
    }
    let subject = caller.map(|Extension(caller)| &caller.0);
    let api = state.node.api.get();
    let (api, permissions) = api
        .and_then(|api| internal::as_subject(&state.node, &api, subject))
        .map_err(OpenSearchError::from)?;
    let ask = async |method, path: &str, body: &Value, permissions: Extensions| {
        let answer = internal::answer_with(api.clone(), method, path, Some(body), permissions);
        match answer.await.map_err(OpenSearchError::from)? {
            (status, answer) if status.is_success() => Ok(answer),
            (status, answer) => Err((status, render::json(&answer, false)).into_response()),
        }
    };
    let convert = Converter::new(state, &content).map_err(OpenSearchError::from)?;
    if !is_there {
        let path = format!("/{}", crate::sm_jobs::encode(&content.index));
        let mappings = json!({"properties": {content.field: {"type": content.kind}}});
        let body = json!({"mappings": mappings});
        ask(Method::PUT, &path, &body, permissions.clone()).await?;
    }
    let features = content.features.into_iter();
    let lines: Vec<Line> = features.map(|feature| convert.line(feature)).collect();
    let written: String = lines.iter().flatten().map(String::as_str).collect();
    let mut answer = json!({"took": 0});
    if !written.is_empty() {
        let path = "/_bulk?pipeline=_none&refresh=wait_for";
        answer = ask(Method::POST, path, &written.into(), permissions).await?;
    }
    let failures = failures(&lines, &answer);
    let count = |list: usize| u64::try_from(list).unwrap_or(u64::MAX);
    let (all, failed) = (count(lines.len()), count(failures.len()));
    let took = answer["took"].as_u64().unwrap_or_default();
    state.node.uploads.add(Upload {
        id: id::generate().map_err(|err| {
            OpenSearchError::from(Failed::without_answer(err.to_string())).into_response()
        })?,
        documents: all,
        failed,
        took,
    });
    let mut told = json!({
        "took": took, "errors": failed > 0, "total": all, "success": all - failed, "failure": failed,
    });
    if failed > 0 {
        told["failures"] = failures.into();
    }
    Ok(told)
}

async fn answer(
    state: &AppState,
    caller: Option<&Extension<Caller>>,
    uri: &Uri,
    query: &Params,
    body: &[u8],
    must_be_new: bool,
) -> Result<Response, Response> {
    params::check(uri, query, &[])?;
    let pretty = render::is_pretty(query)?;
    if !body.is_empty() {
        state.node.uploads.asked();
    }
    let told = upload(state, caller, body, must_be_new).await?;
    Ok(render::json(&told, pretty))
}

/// Handles `POST /_plugins/geospatial/geojson/_upload`: writes the features to a new index.
///
/// # Errors
///
/// 400 for a body that cannot be read, an index that is there, or a type that no field has.
#[utoipa::path(
    post,
    path = "/_plugins/geospatial/geojson/_upload",
    responses(
        (status = 200, description = "How many documents were written, and why the others were not."),
        (status = 400, description = "A body that cannot be read, or the index is there.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&state, caller.as_ref(), &uri, &query, &body, true).await
}

/// Handles `PUT /_plugins/geospatial/geojson/_upload`: writes the features to an index, which is made when it is not
/// there.
///
/// # Errors
///
/// 400 for a body that cannot be read, or a type that no field has.
#[utoipa::path(
    put,
    path = "/_plugins/geospatial/geojson/_upload",
    responses(
        (status = 200, description = "How many documents were written, and why the others were not."),
        (status = 400, description = "A body that cannot be read.")
    )
)]
pub async fn add(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&state, caller.as_ref(), &uri, &query, &body, false).await
}

/// Handles `GET /_plugins/geospatial/_upload/stats`: the uploads since the nodes began.
///
/// # Errors
///
/// 400 for a parameter it does not have.
#[utoipa::path(
    get,
    path = "/_plugins/geospatial/_upload/stats",
    responses((status = 200, description = "`total`, and in `metrics` the latest uploads one by one."))
)]
pub async fn stats(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let shown = state.node.uploads.shown(&state.node.id);
    Ok(render::json(&shown, render::is_pretty(&query)?))
}
