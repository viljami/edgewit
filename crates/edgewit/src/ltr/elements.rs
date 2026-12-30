//! What a store keeps: features, sets of them, and models.

use axum::{
    http::Method,
    response::{IntoResponse, Response},
};
use edgewit_core::{
    error::IndexError,
    search::{ltr::stored, shape_query::indexed},
};
use edgewit_ltr::{
    element::{Element, Validation, id},
    set::FeatureSet,
};
use edgewit_notifications::Refusal;
use serde_json::{Map, Value, json};

use super::{Answer, Ask, refuse};
use crate::{
    error::OpenSearchError, indexed_shapes::refused_by, internal, params, render, sm_jobs::encode,
};

/// The parameters of a request for one element.
const PARAMS: &[&str] = &["routing"];

/// How many elements a list has when it does not say.
const SIZE: i32 = 20;

/// How many documents an element is tried on, and how many of them are ranked.
const TRIED: u32 = 1000;
const RANKED: u32 = 20;

/// How an element is written.
#[derive(Debug, Clone, Copy)]
pub(super) enum Write {
    /// Only when there is none with its name.
    Create,
    /// Whatever is there.
    Replace,
    /// Only when the one there is still the one with this sequence number and term.
    After(u64, u64),
}

/// Handles `GET /_ltr/_{type}/{name}`: an element, as the document that keeps it.
///
/// # Errors
///
/// 404 when it or the store is not there.
#[utoipa::path(
    get,
    path = "/_ltr/_{type}/{name}",
    params(
        ("type" = String, Path, description = "`feature`, `featureset` or `model`."),
        ("name" = String, Path, description = "The name of the element."),
        ("routing" = Option<String>, Query, description = "The routing it was written with.")
    ),
    responses(
        (status = 200, description = "The document."),
        (status = 404, description = "There is no such element.")
    )
)]
pub async fn get(ask: &Ask, kind: &str, name: &str) -> Answer {
    let pretty = ask.checked(PARAMS)?;
    let path = document(ask, kind, name, "");
    ask.pass(Method::GET, &path, pretty).await
}

/// Handles `DELETE /_ltr/_{type}/{name}`.
///
/// # Errors
///
/// 404 when it or the store is not there.
#[utoipa::path(
    delete,
    path = "/_ltr/_{type}/{name}",
    params(
        ("type" = String, Path, description = "`feature`, `featureset` or `model`."),
        ("name" = String, Path, description = "The name of the element."),
        ("routing" = Option<String>, Query, description = "The routing it was written with.")
    ),
    responses(
        (status = 200, description = "The element is gone."),
        (status = 404, description = "There was no such element.")
    )
)]
pub async fn delete(ask: &Ask, kind: &str, name: &str) -> Answer {
    let pretty = ask.checked(PARAMS)?;
    let path = document(ask, kind, name, "");
    ask.pass(Method::DELETE, &path, pretty).await
}

/// Handles `PUT /_ltr/_{type}/{name}`: a new element. With `validation` it is tried in a search first.
///
/// # Errors
///
/// 400 for an element that cannot be used, or without the store, 409 when the name is taken.
#[utoipa::path(
    put,
    path = "/_ltr/_{type}/{name}",
    params(
        ("type" = String, Path, description = "`feature`, `featureset` or `model`."),
        ("name" = String, Path, description = "The name of the element."),
        ("routing" = Option<String>, Query, description = "The routing of its document.")
    ),
    responses(
        (status = 201, description = "The element is there."),
        (status = 400, description = "It cannot be used, or there is no store."),
        (status = 409, description = "The name is taken.")
    )
)]
pub async fn create(ask: &Ask, kind: &str, name: &str) -> Answer {
    let (element, validation, pretty) = requested(ask, kind, name)?;
    store(ask, &element, Write::Create, validation.as_ref(), pretty).await
}

/// Handles `POST /_ltr/_{type}/{name}`: writes a feature or a set, whether there is one with that name or not. A model
/// cannot change.
///
/// # Errors
///
/// 400 for an element that cannot be used, or without the store, 405 for a model.
#[utoipa::path(
    post,
    path = "/_ltr/_{type}/{name}",
    params(
        ("type" = String, Path, description = "`feature` or `featureset`."),
        ("name" = String, Path, description = "The name of the element."),
        ("routing" = Option<String>, Query, description = "The routing of its document.")
    ),
    responses(
        (status = 200, description = "The element has changed."),
        (status = 201, description = "The element is new."),
        (status = 400, description = "It cannot be used, or there is no store."),
        (status = 405, description = "It is a model.")
    )
)]
pub async fn update(ask: &Ask, kind: &str, name: &str) -> Answer {
    let (element, validation, pretty) = requested(ask, kind, name)?;
    if matches!(element, Element::Model(_)) {
        return Err(not_updatable());
    }
    store(ask, &element, Write::Replace, validation.as_ref(), pretty).await
}

/// Handles `GET /_ltr/_{type}`: the elements of a type, as a search answers.
///
/// # Errors
///
/// 404 when the store is not there.
#[utoipa::path(
    get,
    path = "/_ltr/_{type}",
    params(
        ("type" = String, Path, description = "`feature`, `featureset` or `model`."),
        ("prefix" = Option<String>, Query, description = "What the names start with."),
        ("from" = Option<i32>, Query, description = "How many to leave out, 0 without it."),
        ("size" = Option<i32>, Query, description = "How many to show, 20 without it.")
    ),
    responses(
        (status = 200, description = "The elements as hits."),
        (status = 404, description = "There is no store.")
    )
)]
pub async fn list(ask: &Ask, kind: &str) -> Answer {
    let pretty = ask.checked(&["prefix", "from", "size"])?;
    let from = params::int(&ask.query, "from")?.unwrap_or(0);
    let size = params::int(&ask.query, "size")?.unwrap_or(SIZE);
    let mut query = json!({"filter": [{"term": {"type": kind}}]});
    if let Some(prefix) = ask.param("prefix").filter(|prefix| !prefix.is_empty()) {
        query["must"] = json!([{"match": {"name.prefix": prefix}}]);
    }
    let body = json!({"query": {"bool": query}, "from": from, "size": size});
    let api = ask.state.node.api.get().map_err(OpenSearchError::from)?;
    let path = format!("{}/_search", ask.path());
    let answered = internal::answer(api, Method::POST, &path, Some(&body)).await;
    let (status, value) = answered.map_err(OpenSearchError::from)?;
    Ok((status, render::json(&value, pretty)).into_response())
}

/// The path of the document that keeps the element, with `more` parameters.
pub(super) fn document(ask: &Ask, kind: &str, name: &str, more: &str) -> String {
    let (path, id) = (ask.path(), encode(&id(kind, name)));
    // The first `&` of the parameters follows one that changes nothing.
    format!("{path}/_doc/{id}?pretty=false{}{more}", ask.routing())
}

/// The element in the body, which has to be the one that the path names, how to try it, and whether to answer pretty.
fn requested(
    ask: &Ask,
    kind: &str,
    name: &str,
) -> Result<(Element, Option<Validation>, bool), Response> {
    let pretty = ask.checked(PARAMS)?;
    let Some(body) = ask.body()? else {
        return Err(refuse("Missing content or source param."));
    };
    let (element, validation) = Element::parse(&body, name).map_err(OpenSearchError::from)?;
    if element.kind() != kind {
        return Err(refuse(format!(
            "Excepted a [{kind}] but encountered [{}]",
            element.kind()
        )));
    }
    Ok((element, validation, pretty))
}

/// The answer to a change of a model.
pub(super) fn not_updatable() -> Response {
    let reason = "Element of type [model] are not updatable, please create a new one instead.";
    let refusal = Refusal {
        status: 405,
        kind: "illegal_argument_exception",
        reason: reason.to_owned(),
    };
    OpenSearchError::from(refusal).into()
}

/// Writes `element` after a check, and answers as the write does.
pub(super) async fn store(
    ask: &Ask,
    element: &Element,
    write: Write,
    validation: Option<&Validation>,
    pretty: bool,
) -> Answer {
    ask.needs_store()?;
    stored::check(element).map_err(OpenSearchError::from)?;
    if let Some(validation) = validation {
        validate(ask, element, validation).await?;
    }
    let how = match write {
        Write::Create => "&refresh=true&op_type=create".to_owned(),
        Write::Replace => "&refresh=true".to_owned(),
        Write::After(number, term) => {
            format!("&refresh=true&if_seq_no={number}&if_primary_term={term}")
        }
    };
    let path = document(ask, element.kind(), element.name(), &how);
    let api = ask.state.node.api.get().map_err(OpenSearchError::from)?;
    let answered = internal::answer(api, Method::PUT, &path, Some(&element.source())).await;
    let (status, value) = answered.map_err(OpenSearchError::from)?;
    Ok((status, render::json(&value, pretty)).into_response())
}

/// Searches with `element` as `validation` says.
async fn validate(
    ask: &Ask,
    element: &Element,
    validation: &Validation,
) -> Result<(), OpenSearchError> {
    let set;
    let element = match element {
        Element::Feature(feature) => {
            set = Element::Set(FeatureSet {
                name: feature.name.clone(),
                features: vec![feature.clone()],
            });
            &set
        }
        element => element,
    };
    let mut query = Map::new();
    query.insert(element.kind().to_owned(), json!(element.name()));
    query.insert("params".to_owned(), validation.params.clone());
    // As if it had been found in the store.
    query.insert(indexed::FOUND.to_owned(), element.source());
    let body = json!({
        "query": {stored::NAME: Value::Object(query)}, "size": RANKED, "terminate_after": TRIED,
    });
    let index = encode(&validation.index);
    let path = format!("/{index}/_search?allow_partial_search_results=false");
    let api = ask.state.node.api.get()?;
    let (status, value) = internal::answer(api, Method::POST, &path, Some(&body)).await?;
    if status.is_success() {
        return Ok(());
    }
    // The search says what it could not do, and below that why.
    let why = &value["error"]["failed_shards"][0]["reason"]["caused_by"];
    let cause = if why["type"] == "parsing_exception" {
        IndexError::illegal_argument(why["reason"].as_str().unwrap_or_default())
    } else {
        refused_by(&value["error"], &validation.index)
    };
    let refused = IndexError::illegal_argument("Cannot store element, validation failed.");
    Err(refused.with_caused_by(cause).into())
}
