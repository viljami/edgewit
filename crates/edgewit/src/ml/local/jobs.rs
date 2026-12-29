//! Registering and deploying a model beside the requests. The request keeps a task and is answered; the task notes what
//! became of it.

use std::sync::Arc;

use edgewit_ml::{
    Refusal,
    model::{Registration, Source},
    registry::{At, Registry, local::begun},
};
use serde_json::Value;

use super::{clean, configured, held};
use crate::{
    error::OpenSearchError,
    ml::{settings, store},
    node::Node,
    state::AppState,
};

/// Whether `body`, a request to register a model, wants one that runs inside Edgewit.
pub fn is_local(body: &Value) -> bool {
    let function = body["function_name"].as_str();
    !function.is_some_and(|name| name.eq_ignore_ascii_case("remote"))
}

/// Refuses a model whose address may not be used, before anything is fetched.
fn check_address(node: &Node, wanted: &Registration) -> Result<(), Refusal> {
    let Source::Content(content) = &wanted.source else {
        return Ok(());
    };
    let Some(url) = &content.url else {
        return content
            .pretrained(&node.ml.local.repository, &wanted.name)
            .map(drop);
    };
    if !node.settings.is_on(settings::VIA_URL) {
        return Err(Refusal::bad(
            "To upload custom model user needs to enable allow_registering_model_via_url settings. Otherwise please \
             use OpenSearch pre-trained models.",
        ));
    }
    node.ml.local.address(&node.settings, false).check(url)
}

/// Refuses a model that this node cannot run.
///
/// # Errors
///
/// Its configuration asks for something that Edgewit does not have, or this node runs no models.
pub fn check(node: &Node, wanted: &Registration) -> Result<(), Refusal> {
    node.ml.local.check_on()?;
    configured(wanted.config.as_ref()).map(drop)
}

/// Begins to register the model that `body` describes, and to deploy it afterwards with `deploy`.
///
/// # Errors
///
/// It cannot be used, or this node runs no models.
pub async fn register(
    state: &AppState,
    body: &Value,
    deploy: bool,
) -> Result<Value, OpenSearchError> {
    let wanted = Registration::read(body)?;
    check(&state.node, &wanted)?;
    check_address(&state.node, &wanted)?;
    let (wanted, task) = begin(state, move |registry, at| {
        let task = registry.accept(&wanted, at)?;
        Ok((wanted, task))
    })
    .await?;
    let answer = begun(&task, false);
    let state = state.clone();
    tokio::spawn(async move {
        let function = wanted.source.algorithm();
        let done = registered(&state, &task, wanted).await;
        let counts = &state.node.ml.counts;
        counts.count(function, None, "register", done.is_err());
        let id = ended(&state, &task, done).await;
        if let Some(id) = id.filter(|_| deploy)
            && let Err(err) = self::deploy(&state, id).await
        {
            tracing::warn!(
                "a model that was registered cannot be deployed: {}",
                err.reason()
            );
        }
    });
    Ok(answer)
}

/// Keeps a new task, which this node is working on from then on.
pub(in crate::ml) async fn begin<T: Send + 'static>(
    state: &AppState,
    edit: impl FnOnce(&mut Registry, At) -> Result<(T, String), Refusal> + Send + 'static,
) -> Result<(T, String), OpenSearchError> {
    let node = Arc::clone(&state.node);
    store::change(state, move |registry, at| {
        let (made, task) = edit(registry, at)?;
        held(&node.ml.local.running).insert(task.clone());
        Ok((made, task))
    })
    .await
}

/// [`begin`] for a request that does not hold the metadata lock. In a cluster the new task is published at once: a state
/// that came in between and does not have it would take it away.
pub(in crate::ml) async fn begin_later<T: Send + 'static>(
    state: &AppState,
    edit: impl FnOnce(&mut Registry, At) -> Result<(T, String), Refusal> + Send + 'static,
) -> Result<(T, String), OpenSearchError> {
    store::published(state, begin(state, edit)).await
}

/// Notes that `task` is over; when it failed, also why.
pub(in crate::ml) async fn ended<T>(
    state: &AppState,
    task: &str,
    done: Result<T, OpenSearchError>,
) -> Option<T> {
    let done = match done {
        Ok(done) => Some(done),
        Err(err) => {
            let (id, reason) = (task.to_owned(), err.reason().to_owned());
            tracing::warn!("the task {id} of a model failed: {reason}");
            let noted = store::change_later(state, move |registry, at| {
                registry.failed(&id, &reason, at);
                Ok(())
            });
            if let Err(err) = noted.await {
                tracing::warn!("nor could that be noted: {}", err.reason());
            }
            None
        }
    };
    over(state, task);
    done
}

/// Notes that nobody works on `task` any more.
pub(in crate::ml) fn over(state: &AppState, task: &str) {
    held(&state.node.ml.local.running).remove(task);
}

/// Fetches the model `wanted` and keeps it, and gives its id.
async fn registered(
    state: &AppState,
    task: &str,
    mut wanted: Registration,
) -> Result<String, OpenSearchError> {
    let local = &state.node.ml.local;
    let _disk = local.disk.lock().await;
    let pretrained = match &wanted.source {
        Source::Content(content) if content.url.is_none() => {
            Some(content.pretrained(&local.repository, &wanted.name)?)
        }
        _ => None,
    };
    if let Some((dir, archive)) = pretrained {
        let said = local.said(&state.node, &dir).await?;
        wanted.complete(&said, format!("{dir}/{archive}"))?;
        configured(wanted.config.as_ref())?;
    }
    if let Source::Content(content) = &mut wanted.source {
        local.fetch(&state.node, content).await?;
    }
    let task = task.to_owned();
    store::change_later(state, move |registry, at| {
        registry.registered(&task, wanted, at)
    })
    .await
}

/// Begins to deploy the model `id`, which runs inside Edgewit.
///
/// # Errors
///
/// It is not there, or this node runs no models.
pub async fn deploy(state: &AppState, id: String) -> Result<Value, OpenSearchError> {
    state.node.ml.local.check_on()?;
    let (id, task) = begin(state, move |registry, at| {
        let task = registry.begin_deploy(&id, at)?;
        Ok((id, task))
    })
    .await?;
    let answer = begun(&task, true);
    let state = state.clone();
    tokio::spawn(async move {
        let done = deployed(&state, &task, &id).await;
        ended(&state, &task, done).await;
    });
    Ok(answer)
}

/// Loads the model `id`, which shows that it works, and lets it be called.
async fn deployed(state: &AppState, task: &str, id: &str) -> Result<(), OpenSearchError> {
    let node = &state.node;
    let registry = store::read(state).await?;
    let model = registry.model(id)?;
    let loaded = node.ml.local.runner(node, id, model).await;
    let counts = &node.ml.counts;
    counts.count(model.algorithm(), Some(id), "deploy", loaded.is_err());
    loaded?;
    let (id, task) = (id.to_owned(), task.to_owned());
    store::change_later(state, move |registry, at| registry.deployed(&task, &id, at)).await
}

/// Removes the files of models that are no longer there.
pub async fn tidy(state: &AppState) {
    clean(&state.node).await;
}

/// Whether the model `id` runs inside Edgewit. One that is not there does not.
///
/// # Errors
///
/// What is stored cannot be read.
pub async fn runs_here(state: &AppState, id: &str) -> Result<bool, OpenSearchError> {
    let registry = store::read(state).await?;
    let model = registry.models.get(id);
    Ok(model.is_some_and(|model| matches!(model.source, Source::Content(_))))
}
