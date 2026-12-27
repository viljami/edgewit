//! What can be done with a judgment that a language model made: people correct its ratings, and it rates again what
//! failed.

use axum::response::Response;
use edgewit_core::{date_format, error::IndexError, search::now};
use edgewit_relevance::rated::{self, Correction};
use serde_json::{Value, json};

use super::{
    Answer, Ask,
    models::{self, Rating},
    plain, refused,
    store::{Access, Kind, Version, timestamp},
};
use crate::{error::OpenSearchError, internal::Failed, render};

/// How long a retry may show no sign of life before another one can begin: its node may be gone.
const STALE: i64 = 5 * 60 * 1000;

/// The judgment `id` and its version, if a model made it. `what` is not done with others.
async fn judgment(access: &Access, id: &str, what: &str) -> Result<(Value, Version), Response> {
    let found = access.versioned(Kind::Judgments, id).await;
    let found = found.map_err(OpenSearchError::from)?;
    let found = found.ok_or_else(|| refused(404, format!("Judgment not found: {id}")))?;
    if found.0["type"] == "LLM_JUDGMENT" {
        return Ok(found);
    }
    Err(refused(
        400,
        format!("{what} is only supported for LLM_JUDGMENT type"),
    ))
}

/// Handles `PUT /_plugins/_search_relevance/judgments/{id}`: corrects ratings of a language model, or adds those that it
/// did not give.
///
/// # Errors
///
/// 400 for ratings that cannot be used, 404 for a judgment or a query that is not there, 409 while the model rates.
#[utoipa::path(
    put,
    path = "/_plugins/_search_relevance/judgments/{id}",
    params(("id" = String, Path, description = "The judgment.")),
    responses(
        (status = 200, description = "The ratings are corrected."),
        (status = 400, description = "They cannot be used."),
        (status = 404, description = "No such judgment or query."),
        (status = 409, description = "The model still rates.")
    )
)]
pub async fn update(ask: &Ask, id: &str) -> Answer {
    let pretty = ask.checked()?;
    let given = ask.read()?;
    let corrections = Correction::all(given.value("judgmentRatings"));
    let corrections = corrections.map_err(|why| plain(400, &why))?;
    let valid = Correction::valid(&corrections);
    valid.map_err(|why| OpenSearchError::from(IndexError::validation(&why)))?;
    let access = ask.access()?;
    let (mut judgment, version) = judgment(&access, id, "Rating update").await?;
    if let Some(status @ ("PROCESSING" | "RETRYING")) = judgment["status"].as_str() {
        return Err(refused(
            409,
            format!("Judgment is currently {status}; cannot edit ratings until it completes"),
        ));
    }
    let scale = models::scale_of(&judgment["metadata"]).map_err(|name| {
        refused(
            400,
            format!("Judgment records an unrecognized rating type [{name}]; cannot edit ratings"),
        )
    })?;
    for correction in &corrections {
        correction.check(scale).map_err(|why| refused(400, why))?;
    }
    let Some(queries) = judgment["judgmentRatings"].as_array_mut() else {
        return Err(refused(400, "Judgment has no ratings to update"));
    };
    for correction in corrections {
        let applied = correction.apply(queries);
        applied.map_err(|(status, why)| refused(status, why))?;
    }
    finish(&mut judgment);
    let written = access.replace(Kind::Judgments, &judgment, version).await;
    written.map_err(OpenSearchError::from)?;
    let answer = json!({"judgment_id": id, "result": "updated"});
    Ok(render::json(&answer, pretty))
}

/// Says in `judgment` that it is done, and how much of it.
fn finish(judgment: &mut Value) {
    let queries = judgment["judgmentRatings"].take();
    let list = queries.as_array().map_or(&[][..], Vec::as_slice);
    rated::sum_up(&mut judgment["metadata"], list);
    judgment["judgmentRatings"] = queries;
    judgment["status"] = json!("COMPLETED");
    judgment["timestamp"] = json!(timestamp());
}

/// Handles `POST /_plugins/_search_relevance/judgments/{id}/_retry`: has the model rate the documents again that it
/// failed on, in the background.
///
/// # Errors
///
/// 400 when nothing failed, 404 for a judgment that is not there, 409 while the model rates.
#[utoipa::path(
    post,
    path = "/_plugins/_search_relevance/judgments/{id}/_retry",
    params(("id" = String, Path, description = "The judgment.")),
    responses(
        (status = 200, description = "It begins."),
        (status = 400, description = "Nothing failed."),
        (status = 404, description = "No such judgment."),
        (status = 409, description = "The model still rates.")
    )
)]
pub async fn retry(ask: &Ask, id: &str) -> Answer {
    let pretty = ask.checked()?;
    let access = ask.access()?;
    let (mut judgment, version) = judgment(&access, id, "Retry").await?;
    if judgment["status"] == "PROCESSING" {
        return Err(refused(
            409,
            "Cannot retry a judgment whose initial generation is still PROCESSING",
        ));
    }
    if judgment["status"] == "RETRYING" && !is_stale(&judgment["timestamp"]) {
        return Err(refused(
            409,
            "A retry is already in progress for this judgment",
        ));
    }
    let queries = judgment["judgmentRatings"].as_array();
    let queries = queries.filter(|queries| !queries.is_empty());
    let queries = queries.ok_or_else(|| refused(400, "No judgment ratings found"))?;
    if rated::failed(queries).is_empty() {
        return Err(refused(400, "No failed documents to retry"));
    }
    let version = match beat(&access, &mut judgment, version).await {
        Ok(version) => version,
        Err(failed) if failed.status == 409 => {
            return Err(refused(
                409,
                "A concurrent retry is already in progress for this judgment",
            ));
        }
        Err(failed) => return Err(OpenSearchError::from(failed).into()),
    };
    tokio::spawn(rate_again(access, judgment, version));
    let answer = json!({
        "judgment_id": id, "status": "RETRYING", "message": "Retrying failed documents",
    });
    Ok(render::json(&answer, pretty))
}

fn is_stale(since: &Value) -> bool {
    let since = date_format::millis("strict_date_time", since);
    since.is_none_or(|since| now() - since > STALE)
}

/// Writes that the model still rates.
async fn beat(access: &Access, judgment: &mut Value, version: Version) -> Result<Version, Failed> {
    judgment["status"] = json!("RETRYING");
    judgment["timestamp"] = json!(timestamp());
    access.replace(Kind::Judgments, judgment, version).await
}

/// Rates again what failed in `judgment`, and keeps what comes of it, unless somebody deleted the judgment meanwhile.
async fn rate_again(access: Access, mut judgment: Value, mut version: Version) {
    let done = again(&access, &mut judgment, &mut version).await;
    match done {
        Ok(new) => {
            if let Some(queries) = judgment["judgmentRatings"].as_array_mut() {
                rated::retried(queries, new);
            }
            finish(&mut judgment);
        }
        Err(why) => {
            judgment["status"] = json!("ERROR");
            judgment["metadata"]["error"] = json!(why);
        }
    }
    if let Err(failed) = access.replace(Kind::Judgments, &judgment, version).await {
        tracing::warn!(
            "cannot keep the judgment [{}]: {}",
            judgment["id"].as_str().unwrap_or_default(),
            failed.reason
        );
    }
}

async fn again(
    access: &Access,
    judgment: &mut Value,
    version: &mut Version,
) -> Result<Vec<Value>, String> {
    let rating = Rating::of(access.clone(), judgment["metadata"].clone()).await?;
    let queries = judgment["judgmentRatings"].as_array();
    let failed = rated::failed(queries.map_or(&[][..], Vec::as_slice));
    let failed: Vec<(String, Vec<String>)> = failed
        .into_iter()
        .map(|(key, ids)| (key.to_owned(), ids))
        .collect();
    let mut new = Vec::new();
    for (key, ids) in failed {
        new.push(rating.again(&key, &ids).await?);
        *version = beat(access, judgment, *version)
            .await
            .map_err(|failed| failed.reason)?;
    }
    Ok(new)
}
