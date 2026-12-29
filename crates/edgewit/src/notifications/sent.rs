//! `POST /_plugins/_notifications/feature/send/{id}`: a message of the caller's own (ADR 0471).

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_notifications::{event::Event, message::Message};

use super::{Params, limits, load, parse, teams::Keeper};
use crate::{error::OpenSearchError, params, render, state::AppState};

/// Handles `POST /_plugins/_notifications/feature/send/{id}`: sends the message of the body to a channel.
///
/// # Errors
///
/// The message cannot be sent, or did not arrive; the reason says how each address did.
#[utoipa::path(
    post,
    path = "/_plugins/_notifications/feature/send/{id}",
    params(("id" = String, Path, description = "The channel.")),
    responses(
        (status = 200, description = "It arrived: `event_source` and `status_list`."),
        (status = 400, description = "A message that is not whole, or too long."),
        (status = 404, description = "No such channel."),
        (status = 423, description = "The channel is turned off.")
    )
)]
pub async fn post(
    State(state): State<AppState>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let event = Event::parse(&parse(&body)?).map_err(OpenSearchError::from)?;
    let limits = limits::get();
    let checked = event.check(limits.title, limits.text);
    checked
        .and_then(|()| keeper.check())
        .map_err(OpenSearchError::from)?;
    let message = Message {
        title: event.source.title.clone(),
        text: event.text,
    };
    let channels = load(&state).await?;
    let delivery = match keeper.refused(&channels, &id) {
        Some(refused) => refused,
        None => state.node.notifier.deliver(&channels, &id, &message).await,
    };
    let answer = delivery.answer(&event.source);
    Ok(render::json(
        &answer.map_err(OpenSearchError::from)?,
        pretty,
    ))
}
