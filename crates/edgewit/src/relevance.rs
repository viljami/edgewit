//! The Search Relevance Workbench (ADR 0348): `_plugins/_search_relevance`, as OpenSearch's plugin answers it. How good
//! hits are is counted in `edgewit-relevance`. Here are the API of the things that people write ([`query_sets`],
//! [`configurations`], [`judgments`], [`corrected`], [`experiments`]) and read ([`listed`]), the indices that keep them ([`store`]), the
//! experiments that run ([`run`]), and the ratings of language models ([`models`]).

pub mod configurations;
pub mod corrected;
pub mod experiments;
pub mod job;
pub mod judgments;
pub mod listed;
mod models;
pub mod query_sets;
mod run;
pub mod schedules;
pub mod settings;
pub mod stats;
mod store;
mod template;

use axum::{
    Extension,
    body::Bytes,
    extract::{Query, State},
    http::{Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::any,
};
use edgewit_core::id;
use edgewit_notifications::Refusal;
use edgewit_relevance::text;
use edgewit_security::{action::percent_decode, user::User};
use serde_json::{Map, Value};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;

pub use self::stats::Counts;
use self::store::{Access, Kind};
use crate::{
    detectors, documented,
    error::{self, OpenSearchError},
    params, render,
    security::Caller,
    state::AppState,
    ubi,
};

/// The start of the paths.
const PATH: &str = "/_plugins/_search_relevance";

/// These requests in the `OpenAPI` document.
#[derive(OpenApi)]
#[openapi(paths(
    listed::list,
    listed::get,
    listed::search,
    listed::search_post,
    listed::delete,
    query_sets::sample,
    query_sets::create,
    configurations::create,
    judgments::create,
    corrected::update,
    corrected::retry,
    experiments::create,
    experiments::update,
    experiments::validate,
    schedules::create,
    schedules::list,
    schedules::get,
    schedules::delete,
    stats::all,
))]
struct Documented;

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .merge(OpenApiRouter::with_openapi(Documented::openapi()))
        .route(&format!("{PATH}/{{*rest}}"), any(answer))
        .routes(documented(
            &[Method::POST],
            utoipa_axum::routes!(ubi::initialize),
        ))
}

/// A request.
pub struct Ask {
    state: AppState,
    method: Method,
    /// Who asks, when security is on.
    user: Option<User>,
    uri: Uri,
    query: Vec<(String, String)>,
    body: Bytes,
}

type Answer = Result<Response, Response>;

impl Ask {
    /// Checks that the request has no parameters, and says whether the answer is to be pretty.
    fn checked(&self) -> Result<bool, Response> {
        params::check(&self.uri, &self.query, &[])?;
        render::is_pretty(&self.query)
    }

    fn access(&self) -> Result<Access, Response> {
        let access = Access::of(&self.state.engine, &self.state.node, self.user.clone());
        Ok(access.map_err(OpenSearchError::from)?)
    }

    /// The body, which has to be an object.
    fn read(&self) -> Result<Given, Response> {
        match detectors::parse(&self.body)? {
            Value::Object(fields) => Ok(Given(fields)),
            _ => Ok(Given(Map::new())),
        }
    }

    /// Whether a query set may not have so many queries.
    fn is_too_long(&self, queries: usize) -> bool {
        let most = self.state.node.settings.value(settings::MOST_QUERIES);
        let most = most
            .parse()
            .map_or(0, |most: i64| usize::try_from(most).unwrap_or_default());
        queries > most
    }
}

/// What somebody wrote.
struct Given(Map<String, Value>);

impl Given {
    fn value(&self, name: &str) -> &Value {
        self.0.get(name).unwrap_or(&Value::Null)
    }

    /// The text `name`, if it is there.
    fn text(&self, name: &str) -> Result<Option<&str>, Response> {
        match self.value(name) {
            Value::Null => Ok(None),
            Value::String(text) => Ok(Some(text)),
            _ => Err(plain(
                400,
                &format!("Invalid {name}: Field '{name}' must be a string"),
            )),
        }
    }

    /// The whole number `name`, if it is there.
    fn number(&self, name: &str) -> Result<Option<i64>, Response> {
        match self.value(name) {
            Value::Null => Ok(None),
            value => value
                .as_i64()
                .map(Some)
                .ok_or_else(|| wrong(format!("[{name}] must be a whole number"))),
        }
    }

    /// The texts of the list `name`. Something else than a list counts as none.
    fn list(&self, name: &str) -> Vec<String> {
        let list = self.value(name).as_array().into_iter().flatten();
        list.filter_map(|text| text.as_str().map(str::to_owned))
            .collect()
    }

    /// The name and the description, which have at most so many characters.
    fn named(&self, longest: (usize, usize)) -> Result<(String, String), Response> {
        let name = text::check(self.text("name")?, longest.0);
        let name = name.map_err(|why| plain(400, &format!("Invalid name: {why}")))?;
        let Some(description) = self.text("description")? else {
            return Ok((name.to_owned(), String::new()));
        };
        let description = text::check(Some(description), longest.1);
        let description =
            description.map_err(|why| plain(400, &format!("Invalid description: {why}")))?;
        Ok((name.to_owned(), description.to_owned()))
    }
}

/// The longest name and description.
const LONGEST: (usize, usize) = (text::NAME, text::DESCRIPTION);

/// An answer that is only text, as the plugin refuses most of what people write.
fn plain(status: u16, reason: &str) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, reason.to_owned()).into_response()
}

/// An error of the plugin.
fn refused(status: u16, reason: impl Into<String>) -> Response {
    let refusal = Refusal {
        status,
        kind: "search_relevance_exception",
        reason: reason.into(),
    };
    OpenSearchError::from(refusal).into()
}

fn wrong(reason: impl Into<String>) -> Response {
    OpenSearchError::illegal_argument(reason).into()
}

fn missing(id: &str) -> Response {
    let refusal = Refusal {
        status: 404,
        kind: "resource_not_found_exception",
        reason: format!("Document not found: {id}"),
    };
    OpenSearchError::from(refusal).into()
}

/// An id for something new.
fn new_id() -> Result<String, Response> {
    let id =
        id::uuid().map_err(|err| OpenSearchError::from(edgewit_core::error::IndexError::from(err)));
    Ok(id?)
}

const ALL: &[Method] = &[Method::GET, Method::PUT];
const ALL_SETS: &[Method] = &[Method::POST, Method::GET, Method::PUT];
const ONE: &[Method] = &[Method::GET, Method::DELETE];
const ONE_EXPERIMENT: &[Method] = &[Method::GET, Method::DELETE, Method::PATCH];
const ONE_JUDGMENT: &[Method] = &[Method::GET, Method::PUT, Method::DELETE];
const SEARCH: &[Method] = &[Method::GET, Method::POST];
const GET: &[Method] = &[Method::GET];
const POST: &[Method] = &[Method::POST];

async fn answer(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    method: Method,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Answer {
    let is_on = state.node.settings.is_on(settings::ENABLED);
    let ask = Ask {
        state,
        user: caller.map(|Extension(caller)| caller.0.user.clone()),
        uri: uri.clone(),
        query,
        body,
        method: method.clone(),
    };
    let path = uri.path().strip_prefix(PATH).unwrap_or_default();
    let path: Vec<String> = path
        .trim_matches('/')
        .split('/')
        .map(percent_decode)
        .collect();
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    let unknown = || Err(error::no_handler_sync(&method, &uri).into());
    let only = |allowed| Err(error::method_not_allowed(allowed, &method, &uri));
    let [kind, path @ ..] = path.as_slice() else {
        return unknown();
    };
    let Some(kind) = Kind::named(kind) else {
        return numbers(&ask, (kind, path), is_on).unwrap_or_else(unknown);
    };
    let allowed = match (kind, path) {
        (Kind::Queries, []) => ALL_SETS,
        (_, []) => ALL,
        (_, ["_search"]) | (Kind::Experiments, ["schedule"]) => SEARCH,
        (Kind::Experiments, [_]) => ONE_EXPERIMENT,
        (Kind::Judgments, [_]) => ONE_JUDGMENT,
        (_, [_]) | (Kind::Experiments, ["schedule", _]) => ONE,
        (Kind::Judgments, [_, "_retry"]) => POST,
        (Kind::Experiments, [_, "validate"]) => GET,
        _ => return unknown(),
    };
    if !allowed.contains(&method) {
        return only(allowed);
    }
    if !is_on {
        return Err(plain(403, "Search Relevance Workbench is disabled"));
    }
    match (method.as_str(), kind, path) {
        ("GET", _, []) => listed::list(&ask, kind).await,
        ("POST", _, []) => query_sets::sample(&ask).await,
        (_, Kind::Queries, []) => query_sets::create(&ask).await,
        (_, Kind::Configurations, []) => configurations::create(&ask).await,
        (_, Kind::Judgments, []) => judgments::create(&ask).await,
        (_, _, []) => experiments::create(&ask).await,
        (_, _, ["_search"]) => listed::search(&ask, kind).await,
        ("GET", Kind::Experiments, ["schedule"]) => schedules::list(&ask).await,
        (_, Kind::Experiments, ["schedule"]) => schedules::create(&ask).await,
        ("GET", Kind::Experiments, ["schedule", id]) => schedules::get(&ask, id).await,
        ("DELETE", Kind::Experiments, ["schedule", id]) => schedules::delete(&ask, id).await,
        ("GET", _, [id]) => listed::get(&ask, kind, id).await,
        ("DELETE", _, [id]) => listed::delete(&ask, kind, id).await,
        (_, Kind::Judgments, [id]) => corrected::update(&ask, id).await,
        (_, _, [id]) => experiments::update(&ask, id).await,
        (_, Kind::Judgments, [id, ..]) => corrected::retry(&ask, id).await,
        (_, _, [id, ..]) => experiments::validate(&ask, id).await,
    }
}

/// The answer to a request for the numbers: `stats`, `stats/{names}`, or these after the ids of nodes. `None` for
/// another path.
fn numbers(ask: &Ask, (first, rest): (&str, &[&str]), is_on: bool) -> Option<Answer> {
    let (nodes, names) = match (first, rest) {
        ("stats", []) => (None, ""),
        ("stats", [names]) => (None, *names),
        (nodes, ["stats"]) => (Some(nodes), ""),
        (nodes, ["stats", names]) => (Some(nodes), *names),
        _ => return None,
    };
    Some(if ask.method != Method::GET {
        Err(error::method_not_allowed(GET, &ask.method, &ask.uri))
    } else if is_on {
        stats::all(ask, nodes, names)
    } else {
        Err(plain(403, "Search Relevance Workbench is disabled"))
    })
}
