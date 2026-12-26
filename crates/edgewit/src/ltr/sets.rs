//! What becomes of a set of features: more features in it, and models.

use axum::http::{Method, StatusCode};
use edgewit_ltr::{
    asked::{Added, Made},
    element::{Element, Validation},
    feature::{self, Feature},
    model::Model,
    set::{self, FeatureSet, MOST},
};
use serde_json::{Value, json};

use super::{
    Answer, Ask,
    elements::{self, Write, document},
    refuse,
};
use crate::{error::OpenSearchError, internal, params};

const ADD_PARAMS: &[&str] = &["routing", "merge"];

/// A set in the store, and what its document says about itself.
struct Stored {
    set: FeatureSet,
    document: Value,
}

/// Handles `POST /_ltr/_featureset/{name}/_addfeatures`: adds the features in the body to a set, which is made when it is
/// not there.
///
/// # Errors
///
/// 400 without features, for one that cannot be used, or for a name that is in the set, unless `merge` replaces it.
#[utoipa::path(
    post,
    path = "/_ltr/_featureset/{name}/_addfeatures",
    params(
        ("name" = String, Path, description = "The set."),
        ("merge" = Option<bool>, Query, description = "Whether to replace the features with the same names."),
        ("routing" = Option<String>, Query, description = "The routing of the set's document.")
    ),
    responses(
        (status = 200, description = "The set has the features."),
        (status = 201, description = "The set is new."),
        (status = 400, description = "A feature that cannot be added.")
    )
)]
pub async fn add(ask: &Ask, name: &str) -> Answer {
    let pretty = ask.checked(ADD_PARAMS)?;
    let added = added(ask)?;
    if added.features.is_empty() {
        return Err(refuse(
            "features must be provided as a query for the feature store or in the body, none provided",
        ));
    }
    ask.needs_store()?;
    grow(ask, name, added.features, added.validation, pretty).await
}

/// Handles `POST /_ltr/_featureset/{name}/_addfeatures/{query}`: adds features of the store to a set.
///
/// # Errors
///
/// Those of `_addfeatures`, and 400 when no feature has such a name.
#[utoipa::path(
    post,
    path = "/_ltr/_featureset/{name}/_addfeatures/{query}",
    params(
        ("name" = String, Path, description = "The set."),
        ("query" = String, Path, description = "The name of a feature, or what names start with and `*`."),
        ("merge" = Option<bool>, Query, description = "Whether to replace the features with the same names."),
        ("routing" = Option<String>, Query, description = "The routing of the set's document.")
    ),
    responses(
        (status = 200, description = "The set has the features."),
        (status = 201, description = "The set is new."),
        (status = 400, description = "A feature that cannot be added, or none found.")
    )
)]
pub async fn add_found(ask: &Ask, name: &str, query: &str) -> Answer {
    let pretty = ask.checked(ADD_PARAMS)?;
    let added = added(ask)?;
    if !added.features.is_empty() {
        return Err(refuse(
            "features must be provided as a query for the feature store or directly in the body not both",
        ));
    }
    ask.needs_store()?;
    let features = found(ask, query).await?;
    grow(ask, name, features, added.validation, pretty).await
}

/// Handles `POST /_ltr/_featureset/{name}/_createmodel`: makes a model that ranks with the features of a set, as they are
/// now.
///
/// # Errors
///
/// 400 when the set is not there or has another `version`, or for a model that cannot be used, 405 when there is a model
/// with that name.
#[utoipa::path(
    post,
    path = "/_ltr/_featureset/{name}/_createmodel",
    params(
        ("name" = String, Path, description = "The set."),
        ("version" = Option<i64>, Query, description = "The version that the set has to have."),
        ("routing" = Option<String>, Query, description = "The routing of the model's document.")
    ),
    responses(
        (status = 201, description = "The model is there."),
        (status = 400, description = "A set that is not there, or a model that cannot be used."),
        (status = 405, description = "The name is taken.")
    )
)]
pub async fn model(ask: &Ask, name: &str) -> Answer {
    let pretty = ask.checked(&["routing", "version"])?;
    let wanted = version(ask)?;
    let body = ask.body()?.unwrap_or_else(|| json!({}));
    let made = Made::parse(&body).map_err(OpenSearchError::from)?;
    ask.needs_store()?;
    let Some(stored) = read(ask, name).await? else {
        let reason = format!("Stored feature set [{name}] does not exist");
        return Err(refuse(reason));
    };
    let version = stored.document["_version"].as_i64().unwrap_or_default();
    if let Some(wanted) = wanted.filter(|wanted| *wanted != version) {
        return Err(refuse(format!(
            "Stored feature set [{name}] has version [{version}] but [{wanted}] was expected."
        )));
    }
    let model = Element::Model(Box::new(Model {
        name: made.name,
        set: stored.set,
        model: made.model,
    }));
    let write = Write::Create;
    let answer = elements::store(ask, &model, write, made.validation.as_ref(), pretty).await?;
    if answer.status() == StatusCode::CONFLICT {
        return Err(elements::not_updatable());
    }
    Ok(answer)
}

fn version(ask: &Ask) -> Result<Option<i64>, OpenSearchError> {
    let Some(text) = ask.param("version") else {
        return Ok(None);
    };
    let version = text.parse::<i64>().map_err(|_| {
        let reason = format!("Failed to parse long parameter [version] with value [{text}]");
        OpenSearchError::illegal_argument(reason)
    })?;
    if version > 0 {
        return Ok(Some(version));
    }
    let reason = "version must be a strictly positive long value";
    Err(OpenSearchError::illegal_argument(reason))
}

fn added(ask: &Ask) -> Result<Added, OpenSearchError> {
    let body = ask.body()?;
    let added = body.as_ref().map(Added::parse).transpose()?;
    Ok(added.unwrap_or_default())
}

/// Adds `features` to the set `name`.
async fn grow(
    ask: &Ask,
    name: &str,
    features: Vec<Feature>,
    validation: Option<Validation>,
    pretty: bool,
) -> Answer {
    let merge = params::boolean(&ask.query, "merge")?.unwrap_or(false);
    let stored = read(ask, name).await?;
    let (set, write) = if let Some(Stored { set, document }) = stored {
        let number = |name: &str| document[name].as_u64().unwrap_or_default();
        let write = Write::After(number("_seq_no"), number("_primary_term"));
        (set, write)
    } else {
        let (name, features) = (name.to_owned(), Vec::new());
        (FeatureSet { name, features }, Write::Create)
    };
    let set = set.with(features, merge).map_err(OpenSearchError::from)?;
    elements::store(ask, &Element::Set(set), write, validation.as_ref(), pretty).await
}

/// The set `name`, if the store has it.
async fn read(ask: &Ask, name: &str) -> Result<Option<Stored>, OpenSearchError> {
    let api = ask.state.node.api.get()?;
    let path = document(ask, set::TYPE, name, "");
    let read = internal::send(api, Method::GET, &path, None).await;
    let document = match read {
        Ok(document) => document,
        Err(failed) if failed.status == 404 => return Ok(None),
        Err(failed) => return Err(failed.into()),
    };
    match Element::stored(&document["_source"], set::TYPE)? {
        Element::Set(set) => Ok(Some(Stored { set, document })),
        _ => Ok(None),
    }
}

/// The features of the store whose names `query` describes.
async fn found(ask: &Ask, query: &str) -> Result<Vec<Feature>, OpenSearchError> {
    let start = query.trim_end_matches('*');
    let named = match (start.len() < query.len(), start) {
        (true, "") => json!({"match_all": {}}),
        (true, start) => json!({"match": {"name.prefix": start}}),
        (false, name) => json!({"match": {"name": name}}),
    };
    let body = json!({
        "query": {"bool": {"must": [named, {"match": {"type": feature::TYPE}}]}}, "size": MOST,
    });
    let api = ask.state.node.api.get()?;
    let path = format!("{}/_search", ask.path());
    let answer = internal::send(api, Method::POST, &path, Some(&body)).await?;
    let refuse = |what: &str| {
        let reason = format!("The feature query [{query}] {what}");
        Err(OpenSearchError::illegal_argument(reason))
    };
    let hits = answer["hits"]["hits"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if hits.is_empty() {
        return refuse("returned no features");
    }
    if answer["hits"]["total"]["value"].as_u64() > u64::try_from(MOST).ok() {
        return refuse("returns too many features");
    }
    let mut features = Vec::new();
    for hit in hits {
        if let Element::Feature(feature) = Element::stored(&hit["_source"], feature::TYPE)? {
            features.push(feature);
        }
    }
    Ok(features)
}
