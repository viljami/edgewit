//! What writing detectors and writing forecasters have in common: reading the one in a request, and changing the stored
//! ones.

use edgewit_core::{id, search::now};
use edgewit_detector::{
    Refusal,
    definition::{Definition, Purpose},
};
use edgewit_security::user::User;
use serde_json::{Value, json};

use super::{
    Who,
    access::Access,
    check, parse,
    store::{self, Entry, Stored},
    user,
};
use crate::{error::OpenSearchError, state::AppState};

/// How many detectors there can be, without categories and with some, as in OpenSearch.
const MOST: (usize, usize) = (1000, 10);

/// The detector in `body`, which can be used, and who wrote it.
pub(crate) async fn requested(
    state: &AppState,
    purpose: Purpose,
    caller: Who,
    body: &[u8],
) -> Result<(Definition, Option<User>), OpenSearchError> {
    let mut detector = Definition::of(purpose, &parse(body)?)?;
    with_ids(&mut detector)?;
    let user = user(&state.node, caller)?;
    check::authorized(&state.node, user.as_ref(), &detector)?;
    check::check(&state.engine, &detector)?;
    let access = Access::to(purpose, (&state.engine, &state.node), user.clone())?;
    check::documents(&access, &detector).await?;
    Ok((detector, user))
}

/// Gives the features ids that have none.
pub(crate) fn with_ids(detector: &mut Definition) -> Result<(), OpenSearchError> {
    let missing = detector
        .features
        .iter()
        .filter(|feature| feature.id.is_none());
    let ids: Vec<String> = missing.map(|_| generate()).collect::<Result<_, _>>()?;
    let mut ids = ids.into_iter();
    detector.name_features(|| ids.next().unwrap_or_default());
    Ok(())
}

pub(crate) fn generate() -> Result<String, OpenSearchError> {
    let id = id::generate();
    id.map_err(|err| Refusal::status(500, err.to_string()).into())
}

/// Stores the detector `id` that a user wrote, as a new one or in place of the one there `is`.
pub(crate) fn write<'a>(
    stored: &'a mut Stored,
    id: &str,
    (mut new, user): (Definition, Option<User>),
    is: bool,
) -> Result<&'a Entry, Refusal> {
    fits(stored, id, &new, is)?;
    let old = stored.detectors.get(id).cloned();
    let now = now();
    if let Some(Ok(old)) = old.as_ref().map(Entry::definition)
        && new.purpose == Purpose::Forecast
        && (&old.categories, &old.result_index) != (&new.categories, &new.result_index)
    {
        new.broke(now);
    }
    let since = match old.as_ref().map(|old| (old.since, old.definition())) {
        Some((since, Ok(old))) if !old.is_other_stream(&new) => since,
        _ => now,
    };
    let entry = Entry {
        version: old.as_ref().map_or(0, |old| old.version),
        seq_no: 0,
        detector: new.render(now),
        user,
        since,
        job: old.as_ref().and_then(|old| old.job.clone()),
        live: old.as_ref().and_then(|old| old.live.clone()),
        past: old.and_then(|old| old.past),
    };
    Ok(stored.put(id, entry))
}

/// Checks that the name of `new` is not that of another than `id`, and that there is room for it unless it `is` there.
///
/// # Errors
///
/// 409 for the name, 400 when there are too many.
pub(crate) fn fits(stored: &Stored, id: &str, new: &Definition, is: bool) -> Result<(), Refusal> {
    let others = || stored.detectors.iter().filter(|(other, _)| *other != id);
    if others().any(|(_, other)| other.detector["name"] == new.name.as_str()) {
        return Err(new.purpose.taken(&new.name));
    }
    let same = others().filter(|(_, other)| other.is_parted() == new.is_parted());
    let most = if new.is_parted() { MOST.1 } else { MOST.0 };
    if !is && same.count() >= most {
        return Err(new.purpose.too_many(most, new.is_parted()));
    }
    Ok(())
}

/// The answer to writing the detector `id`.
pub(crate) fn written(id: &str, entry: &Entry) -> Value {
    json!({
        "_id": id,
        "_version": entry.version,
        "_seq_no": entry.seq_no,
        (entry.purpose().shown_as()): entry.detector,
        "_primary_term": 1,
    })
}

/// Checks that the detector `id` does nothing now.
pub(crate) fn idle(id: &str, entry: &Entry) -> Result<(), Refusal> {
    if entry.on_since().is_some() {
        return Err(Refusal::status(400, format!("Job is running: {id}")));
    }
    if entry.looks_back() && entry.purpose() == Purpose::Detect {
        return Err(Refusal::status(400, "Historical is running"));
    }
    Ok(())
}

/// Deletes the detector `id`, which does nothing now, and what it knows.
///
/// # Errors
///
/// 400 for one that runs, 404 without the id.
pub(crate) async fn delete(
    state: &AppState,
    purpose: Purpose,
    id: String,
) -> Result<Value, OpenSearchError> {
    let gone = id.clone();
    let answer = store::edit(state, purpose, move |stored| {
        let entry = stored.get(&id)?;
        idle(&id, entry)?;
        let version = entry.version + 1;
        let seq_no = stored.next;
        stored.next += 1;
        stored.detectors.remove(&id);
        Ok(json!({
            "_index": purpose.indices().0,
            "_id": id,
            "_version": version,
            "result": "deleted",
            "forced_refresh": true,
            "_shards": {"total": 2, "successful": 1, "failed": 0},
            "_seq_no": seq_no,
            "_primary_term": 1,
        }))
    });
    let answer = answer.await?;
    if let Ok(access) = Access::to(purpose, (&state.engine, &state.node), None) {
        tokio::spawn(async move { access.forget(&gone).await });
    }
    Ok(answer)
}

#[cfg(test)]
mod tests;
