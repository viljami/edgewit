//! Experiments: writing one, which starts it, and what can be done with one that ran.

use axum::response::Response;
use edgewit_relevance::{
    signature::{Gone, Signature, gone},
    text,
};
use serde_json::{Value, json};

use super::{
    Answer, Ask, Given, missing, new_id, plain, refused,
    run::{Run, Type},
    store::{Access, Kind, timestamp},
    wrong,
};
use crate::{error::OpenSearchError, render};

/// Handles `PUT /_plugins/_search_relevance/experiments`: searches for each query of a query set with one or two search
/// configurations, in the background, and measures the hits.
///
/// # Errors
///
/// 400 for an experiment that cannot be used, or that names something that is not there.
#[utoipa::path(
    put,
    path = "/_plugins/_search_relevance/experiments",
    responses(
        (status = 200, description = "The `experiment_id`."),
        (status = 400, description = "It cannot be used.")
    )
)]
pub async fn create(ask: &Ask) -> Answer {
    let pretty = ask.checked()?;
    let given = ask.read()?;
    let name = optional(&given, "name", text::NAME)?;
    let description = optional(&given, "description", text::DESCRIPTION)?;
    let kind = given.value("type").as_str().and_then(Type::named);
    let kind = kind.ok_or_else(|| wrong("Invalid or missing experiment type"))?;
    let size = given.number("size")?;
    let size = size.and_then(|size| u64::try_from(size).ok());
    let size = size.ok_or_else(|| wrong("size is required"))?;
    let configurations = given.list("searchConfigurationList");
    check_count(kind, &configurations)?;
    let judgments = given.list("judgmentList");
    let access = ask.access()?;
    let set = given.text("querySetId")?.unwrap_or_default().to_owned();
    let set_found = access.referred(Kind::Queries, &set).await?;
    let mut run = Run {
        id: new_id()?,
        kind,
        size,
        set: set_found,
        configurations: Vec::new(),
        judgments: Vec::new(),
        access,
        scheduled: None,
    };
    for id in &configurations {
        let found = run.access.referred(Kind::Configurations, id).await?;
        run.configurations.push(found);
    }
    for id in &judgments {
        let found = run.access.referred(Kind::Judgments, id).await?;
        run.judgments.push(found);
    }
    let name = name.unwrap_or_else(|| format!("{}-{}", kind.name(), &run.id[..8]));
    let mut experiment = json!({
        "id": run.id, "timestamp": timestamp(), "name": name, "type": kind.name(), "status": "PROCESSING",
        "querySetId": set, "searchConfigurationList": configurations, "judgmentList": judgments, "size": size,
        "isScheduled": false, "scheduledExperimentJobId": null, "results": [],
    });
    if let Some(description) = description {
        experiment["description"] = json!(description);
    }
    let written = run.access.put(Kind::Experiments, &experiment).await;
    written.map_err(OpenSearchError::from)?;
    let answer = json!({"experiment_id": run.id, "experiment_result": "CREATED"});
    ask.state.node.relevance.ran(kind);
    tokio::spawn(run.run());
    Ok(render::json(&answer, pretty))
}

/// The text `name` without spaces around it, when there is something in it.
fn optional(given: &Given, name: &str, longest: usize) -> Result<Option<String>, Response> {
    let text = given.text(name)?.map(str::trim);
    let Some(text) = text.filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    let checked = text::check(Some(text), longest);
    checked.map_err(|why| plain(400, &format!("Invalid {name}: {why}")))?;
    Ok(Some(text.to_owned()))
}

fn check_count(kind: Type, configurations: &[String]) -> Result<(), Response> {
    let name = kind.name();
    match (kind, configurations) {
        (_, []) => Err(wrong("searchConfigurationList cannot be null or empty")),
        (Type::Pairwise, [one, other]) if one == other => Err(refused(
            400,
            format!("{name} requires distinct search configurations"),
        )),
        (Type::Pairwise, [_, _]) | (Type::Pointwise | Type::Hybrid, [_]) => Ok(()),
        (Type::Pairwise, _) => Err(refused(
            400,
            format!("{name} requires exactly 2 search configurations"),
        )),
        _ => Err(refused(
            400,
            format!("{name} requires exactly 1 search configuration"),
        )),
    }
}

/// Handles `PATCH /_plugins/_search_relevance/experiments/{id}`: changes the `name` or the `description`.
///
/// # Errors
///
/// 400 without either, 404 for an experiment that is not there, and 409 for one that runs.
#[utoipa::path(
    patch,
    path = "/_plugins/_search_relevance/experiments/{id}",
    params(("id" = String, Path, description = "The experiment.")),
    responses(
        (status = 200, description = "It is changed."),
        (status = 400, description = "There is nothing to change."),
        (status = 404, description = "No such experiment."),
        (status = 409, description = "It runs.")
    )
)]
pub async fn update(ask: &Ask, id: &str) -> Answer {
    let pretty = ask.checked()?;
    let given = ask.read()?;
    let mut changed = json!({});
    for (name, longest) in [("name", text::NAME), ("description", text::DESCRIPTION)] {
        if let Some(text) = optional(&given, name, longest)? {
            changed[name] = json!(text);
        }
    }
    if changed == json!({}) {
        return Err(plain(
            400,
            "At least one of 'name' or 'description' must be provided for update",
        ));
    }
    let access = ask.access()?;
    if experiment(&access, id).await?["status"] == "PROCESSING" {
        return Err(refused(
            409,
            "Cannot patch experiment while it is in PROCESSING status. Please wait for it to complete.",
        ));
    }
    let written = access.change(Kind::Experiments, id, &changed).await;
    written.map_err(OpenSearchError::from)?;
    let answer = json!({"experiment_id": id, "experiment_result": "updated"});
    Ok(render::json(&answer, pretty))
}

async fn experiment(access: &Access, id: &str) -> Result<Value, Response> {
    let found = access.get(Kind::Experiments, id).await;
    let found = found.map_err(OpenSearchError::from)?;
    found.ok_or_else(|| missing(id))
}

/// Handles `GET /_plugins/_search_relevance/experiments/{id}/validate`: whether what the experiment used is still the
/// same.
///
/// # Errors
///
/// 404 for an experiment that is not there.
#[utoipa::path(
    get,
    path = "/_plugins/_search_relevance/experiments/{id}/validate",
    params(("id" = String, Path, description = "The experiment.")),
    responses(
        (status = 200, description = "The `status`, `VALID`, `DRIFTED` or `UNAVAILABLE`, and the `drifted_inputs`."),
        (status = 404, description = "No such experiment.")
    )
)]
pub async fn validate(ask: &Ask, id: &str) -> Answer {
    let pretty = ask.checked()?;
    let access = ask.access()?;
    let experiment = experiment(&access, id).await?;
    let answer = match Signature::stored(&experiment) {
        None => json!({
            "status": "UNAVAILABLE", "drifted_inputs": [],
            "message": "Experiment input signature is not available for this experiment (legacy or in-flight run).",
        }),
        Some(then) => match signature(&access, &experiment).await? {
            Ok(now) => then.compared(&now),
            Err(what) => gone(what),
        },
    };
    Ok(render::json(&answer, pretty))
}

/// The signature of what `experiment` names, as it is now.
async fn signature(
    access: &Access,
    experiment: &Value,
) -> Result<Result<Signature, Gone>, Response> {
    let mut found = [Vec::new(), Vec::new(), Vec::new()];
    let parts = [
        ("querySetId", Kind::Queries, Gone::Queries),
        (
            "searchConfigurationList",
            Kind::Configurations,
            Gone::Configuration,
        ),
        ("judgmentList", Kind::Judgments, Gone::Judgment),
    ];
    for ((field, kind, gone), found) in parts.into_iter().zip(&mut found) {
        let ids = match &experiment[field] {
            Value::Array(ids) => ids.as_slice(),
            id => std::slice::from_ref(id),
        };
        for id in ids.iter().filter_map(Value::as_str) {
            let document = access.get(kind, id).await.map_err(OpenSearchError::from)?;
            let Some(document) = document else {
                return Ok(Err(gone));
            };
            found.push(document);
        }
    }
    let [set, configurations, judgments] = &found;
    let set = set.first().unwrap_or(&Value::Null);
    Ok(Ok(Signature::of(set, configurations, judgments)))
}
