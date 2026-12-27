//! Takes away what a workflow made.

use std::collections::HashSet;

use edgewit_flow::{
    Refusal,
    act::{is_guarded, undo},
    state::Resource,
};

use super::{Asker, store};
use crate::state::AppState;

/// Those of `resources` that cannot be removed, the last one first. One can stand in the way of another that was made later,
/// so it goes on until nothing more can be.
async fn left(asker: &Asker, mut resources: Vec<Resource>) -> Vec<Resource> {
    resources.reverse();
    loop {
        let count = resources.len();
        let mut left = Vec::new();
        for resource in resources {
            let Some(request) = undo(&resource) else {
                continue;
            };
            match asker.ask(&request).await {
                Ok(_) => {}
                Err(refusal) if refusal.status == 404 => {}
                Err(refusal) => {
                    let (named, why) = (resource.named(), refusal.reason);
                    tracing::info!("{named} of a workflow was not removed: {why}");
                    left.push(resource);
                }
            }
        }
        if left.is_empty() || left.len() == count {
            return left;
        }
        resources = left;
    }
}

/// The names of `resources`, each once.
fn named(resources: &[Resource]) -> String {
    let mut names = Vec::new();
    for name in resources.iter().map(Resource::named) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

/// Takes away all that the workflow `id` made, but only those indices and pipelines that are `allowed`.
///
/// # Errors
///
/// 404 without the workflow, 403 when something is left that is not allowed, and 202 when something could not be removed.
pub(super) async fn all(
    state: AppState,
    asker: Asker,
    id: String,
    allowed: HashSet<String>,
) -> Result<(), Refusal> {
    let made = store::read(&state).await?.removable(&id)?;
    let is_kept = |made: &Resource| is_guarded(made) && !allowed.contains(&made.resource_id);
    let (guarded, free): (Vec<_>, Vec<_>) = made.into_iter().partition(is_kept);
    let mut failed = left(&asker, free).await;
    failed.reverse();
    let stay: Vec<Resource> = failed.iter().chain(&guarded).cloned().collect();
    store::change(&state, move |registry, now| {
        registry.removed(&id, stay, now);
        Ok(())
    })
    .await?;
    let mut said = Vec::new();
    if !failed.is_empty() {
        said.push(format!(
            "Failed to deprovision some resources: [{}].",
            named(&failed)
        ));
    }
    if !guarded.is_empty() {
        said.push(format!(
            "These resources require the allow_delete parameter to deprovision: [{}].",
            named(&guarded)
        ));
    }
    if said.is_empty() {
        return Ok(());
    }
    let status = if failed.is_empty() { 403 } else { 202 };
    Err(Refusal::new(status, said.join(" ")))
}
