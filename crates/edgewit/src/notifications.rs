//! Notification channels (ADR 0194): `_plugins/_notifications`, as the plugin of OpenSearch answers it. The channels and
//! the messages are `edgewit-notifications`; here are the API, the file ([`store`]) and the sending ([`send`]).

pub mod address;
pub mod connect;
pub mod limits;
pub mod send;
pub mod sent;
pub mod store;
pub mod teams;

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use edgewit_core::{error::IndexError, id};
use edgewit_notifications::{
    Refusal,
    channels::{Channels, list::PARAMS, requested, requested_id},
    event::Source,
    message::Message,
};
use serde_json::{Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use teams::Keeper;

use crate::{
    config::notifications::Notifications, documented, error::OpenSearchError, indices::blocking,
    params, render, secret_file::password::Password, security::audit::now_millis, state::AppState,
};

/// Several ids of configurations, with commas between them.
const IDS: &str = "config_id_list";

/// The most bytes that all channels have together: every message reads them.
const MAX_BYTES: usize = 10 * 1024 * 1024;

type Params = Vec<(String, String)>;

/// How the node signs in at a mail server.
#[derive(Debug)]
struct Login {
    host: String,
    user: String,
    password: Password,
}

/// What sending needs of the node.
#[derive(Debug, Default)]
pub struct Notifier {
    connector: connect::Connector,
    /// The login for each mail server, by the name of its `smtp_account`.
    logins: BTreeMap<String, Login>,
    /// Held while the channels are read and replaced.
    file: Mutex<()>,
}

impl Notifier {
    /// The notifier `config` describes.
    ///
    /// # Errors
    ///
    /// The authorities of `ca_file` cannot be read.
    pub fn new(config: &Notifications) -> Result<Self, String> {
        let logins = config.email.iter().filter_map(|(name, account)| {
            let key = format!("notifications.email.{name}.password_file");
            let file = account.password_file.as_deref();
            let password = Password::of(account.password.as_ref(), file, &key)?;
            let login = Login {
                host: account.host.clone()?,
                user: account.username.clone()?,
                password,
            };
            Some((name.clone(), login))
        });
        Ok(Self {
            connector: connect::Connector::new(config)?,
            logins: logins.collect(),
            file: Mutex::default(),
        })
    }
}

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::GET, Method::POST, Method::DELETE],
            routes!(list, create, delete_many),
        ))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::DELETE],
            routes!(get, update, delete),
        ))
        .routes(documented(&[Method::GET], routes!(features)))
        .routes(documented(&[Method::GET], routes!(channels)))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(test, test_post),
        ))
        .routes(documented(&[Method::POST], routes!(sent::post)))
}

/// Handles `POST /_plugins/_notifications/configs`: makes a channel, a mail server or a group of addresses.
///
/// # Errors
///
/// 400 for a configuration that cannot be used, 409 for an id that is taken.
#[utoipa::path(
    post,
    path = "/_plugins/_notifications/configs",
    responses(
        (status = 200, description = "`config_id`."),
        (status = 400, description = "A configuration that cannot be used."),
        (status = 409, description = "The id is taken.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let body = parse(&body)?;
    change(&state, &query, move |channels, now| {
        let id = match requested_id(&body)? {
            Some(id) => id.to_owned(),
            None => id::generate().map_err(|err| Refusal::status(500, err.to_string()))?,
        };
        let config = requested(&body)?;
        keeper.check()?;
        keeper.check_mail(channels, &config)?;
        channels.create(&id, config, keeper.access(), now)?;
        Ok(json!({"config_id": id}))
    })
    .await
}

/// Handles `PUT /_plugins/_notifications/configs/{id}`: replaces a configuration by one of the same type.
///
/// # Errors
///
/// 400 for a configuration that cannot be used, 404 without the id, 409 for another type.
#[utoipa::path(
    put,
    path = "/_plugins/_notifications/configs/{id}",
    params(("id" = String, Path, description = "The configuration.")),
    responses(
        (status = 200, description = "`config_id`."),
        (status = 404, description = "No such configuration."),
        (status = 409, description = "The type is another one.")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let body = parse(&body)?;
    change(&state, &query, move |channels, now| {
        let config = requested(&body)?;
        keeper.check()?;
        keeper.check_mail(channels, &config)?;
        keeper.check_use(channels, [id.as_str()])?;
        channels.update(&id, config, now)?;
        Ok(json!({"config_id": id}))
    })
    .await
}

/// Handles `DELETE /_plugins/_notifications/configs/{id}`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    delete,
    path = "/_plugins/_notifications/configs/{id}",
    params(("id" = String, Path, description = "The configuration.")),
    responses(
        (status = 200, description = "`delete_response_list`."),
        (status = 404, description = "No such configuration.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    change(&state, &query, move |channels, _| {
        keeper.check()?;
        keeper.check_use(channels, [id.as_str()])?;
        channels.delete(&[&id])
    })
    .await
}

/// Handles `DELETE /_plugins/_notifications/configs?config_id_list=…`: removes all of them, or none.
///
/// # Errors
///
/// 400 when it names no id, 404 for one that is not there.
#[utoipa::path(
    delete,
    path = "/_plugins/_notifications/configs",
    params(("config_id_list" = Option<String>, Query, description = "The configurations, separated by commas.")),
    responses(
        (status = 200, description = "`delete_response_list`."),
        (status = 400, description = "No id."),
        (status = 404, description = "One of them is not there.")
    )
)]
pub async fn delete_many(
    State(state): State<AppState>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["config_id", IDS])?;
    let named = params::last(&query, IDS).or_else(|| params::last(&query, "config_id"));
    let ids: Vec<String> = named
        .unwrap_or_default()
        .split(',')
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    if ids.is_empty() {
        let plain = [(header::CONTENT_TYPE, "text/plain; charset=UTF-8")];
        let text = "either config_id or config_id_list is required";
        return Err((StatusCode::BAD_REQUEST, plain, text).into_response());
    }
    change(&state, &query, move |channels, _| {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        keeper.check()?;
        keeper.check_use(channels, ids.iter().copied())?;
        channels.delete(&ids)
    })
    .await
}

/// Handles `GET /_plugins/_notifications/configs`: the configurations that the parameters ask for.
///
/// # Errors
///
/// 400 for an unknown parameter, 404 for an id that is not there.
#[utoipa::path(
    get,
    path = "/_plugins/_notifications/configs",
    responses((status = 200, description = "`config_list`, a page of the `total_hits` that fit."))
)]
pub async fn list(
    State(state): State<AppState>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    keeper.check().map_err(OpenSearchError::from)?;
    let mut channels = load(&state).await?;
    let ids = Channels::named(&query);
    if ids.is_empty() {
        keeper.narrow(&mut channels);
    } else if ids.iter().all(|id| channels.get(id).is_some()) {
        keeper
            .check_use(&channels, ids)
            .map_err(OpenSearchError::from)?;
    }
    let found = channels.list(&query);
    Ok(render::json(&found.map_err(OpenSearchError::from)?, pretty))
}

/// Handles `GET /_plugins/_notifications/configs/{id}`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_notifications/configs/{id}",
    params(("id" = String, Path, description = "The configuration.")),
    responses(
        (status = 200, description = "`config_list` with this one."),
        (status = 404, description = "No such configuration.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    keeper.check().map_err(OpenSearchError::from)?;
    let channels = load(&state).await?;
    let usable = keeper.check_use(&channels, [id.as_str()]);
    let found = usable.and_then(|()| channels.show(&id));
    Ok(render::json(&found.map_err(OpenSearchError::from)?, pretty))
}

/// Handles `GET /_plugins/_notifications/features`: the types of configurations there are.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_notifications/features",
    responses((status = 200, description = "`allowed_config_type_list` and `plugin_features`."))
)]
pub async fn features(uri: Uri, Query(query): Query<Params>) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let limits = limits::get();
    let features = json!({
        "allowed_config_type_list": limits.kinds,
        "plugin_features": {"tooltip_support": limits.has_tooltips.to_string()},
    });
    Ok(render::json(&features, pretty))
}

/// Handles `GET /_plugins/_notifications/channels`: the names of the channels, without their addresses.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_notifications/channels",
    responses((status = 200, description = "`channel_list`."))
)]
pub async fn channels(
    State(state): State<AppState>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    keeper.check().map_err(OpenSearchError::from)?;
    let mut channels = load(&state).await?;
    keeper.narrow(&mut channels);
    Ok(render::json(&channels.features(), pretty))
}

/// Handles `POST /_plugins/_notifications/feature/test/{id}`: sends a message that says it is a test.
///
/// # Errors
///
/// The message did not arrive; the reason says how each address did.
#[utoipa::path(
    post,
    path = "/_plugins/_notifications/feature/test/{id}",
    params(("id" = String, Path, description = "The channel.")),
    responses(
        (status = 200, description = "It arrived: `event_source` and `status_list`."),
        (status = 404, description = "No such channel."),
        (status = 423, description = "The channel is turned off.")
    )
)]
pub async fn test_post(
    state: State<AppState>,
    id: Path<String>,
    keeper: Keeper,
    uri: Uri,
    query: Query<Params>,
) -> Result<Response, Response> {
    test(state, id, keeper, uri, query).await
}

/// Handles `GET /_plugins/_notifications/feature/test/{id}`, which does what `POST` does.
///
/// # Errors
///
/// Those of `POST`.
#[utoipa::path(
    get,
    path = "/_plugins/_notifications/feature/test/{id}",
    params(("id" = String, Path, description = "The channel.")),
    responses((status = 200, description = "It arrived: `event_source` and `status_list`."))
)]
pub async fn test(
    State(state): State<AppState>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    keeper.check().map_err(OpenSearchError::from)?;
    let message = Message {
        title: format!("Test Message Title-{id}"),
        text: format!("Test message content body for config id {id}"),
    };
    let channels = load(&state).await?;
    let delivery = match keeper.refused(&channels, &id) {
        Some(refused) => refused,
        None => state.node.notifier.deliver(&channels, &id, &message).await,
    };
    let answer = delivery.answer(&Source::new(message.title, id));
    Ok(render::json(
        &answer.map_err(OpenSearchError::from)?,
        pretty,
    ))
}

/// The JSON of a request's body.
pub(crate) fn parse(body: &[u8]) -> Result<Value, OpenSearchError> {
    if body.is_empty() {
        return Err(IndexError::parse("request body is required").into());
    }
    serde_json::from_slice(body)
        .map_err(|err| IndexError::parse(format!("Failed to parse the request body: {err}")).into())
}

/// Applies `edit` to the channels, stores them, and answers what `edit` says. It gets the time.
async fn change(
    state: &AppState,
    query: &Params,
    edit: impl FnOnce(&mut Channels, i64) -> Result<Value, Refusal> + Send + 'static,
) -> Result<Response, Response> {
    let pretty = render::is_pretty(query)?;
    let node = Arc::clone(&state.node);
    let answer = blocking(move || {
        let _file = node
            .notifier
            .file
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut channels = store::load(&node.data_dir)?;
        let before = channels.size();
        let answer = edit(&mut channels, now_millis());
        if answer.is_ok() {
            if channels.size() > MAX_BYTES.max(before) {
                let reason =
                    format!("All channels together would have more than {MAX_BYTES} bytes");
                return Ok(Err(Refusal::bad(reason)));
            }
            store::save(&node.data_dir, &channels)?;
        }
        Ok(answer)
    })
    .await?;
    Ok(render::json(
        &answer.map_err(OpenSearchError::from)?,
        pretty,
    ))
}

pub(crate) async fn load(state: &AppState) -> Result<Channels, OpenSearchError> {
    let node = Arc::clone(&state.node);
    blocking(move || Ok(store::load(&node.data_dir)?)).await
}
