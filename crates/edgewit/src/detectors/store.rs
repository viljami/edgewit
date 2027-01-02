//! The detectors, kept in `<data_dir>/_anomaly_detection/detectors.json`, and the forecasters in
//! `<data_dir>/_forecast/forecasters.json`, replaced atomically on every change and published to the cluster. Each has the user it searches as, so only this process's user may read the directory.

use std::{collections::BTreeMap, io, path::Path, sync::Arc};

use edgewit_core::{atomic_file, engine::Engine};
use edgewit_detector::{
    Refusal,
    definition::{Definition, Purpose},
    task::Task,
};
use edgewit_security::user::User;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Detectors, access::Access, held};
use crate::{
    cluster::route::changing_state, error::OpenSearchError, indices::blocking, node::Node,
    state::AppState,
};

/// The file of those of a purpose, below `data_dir`.
#[must_use]
pub const fn file(purpose: Purpose) -> &'static str {
    match purpose {
        Purpose::Detect => "_anomaly_detection/detectors.json",
        Purpose::Forecast => "_forecast/forecasters.json",
    }
}

/// The most bytes that all detectors have together: the job reads them every second.
const MAX_BYTES: usize = 10 * 1024 * 1024;

/// All detectors by their ids.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stored {
    /// The number of the next change.
    pub next: u64,
    pub detectors: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub version: u64,
    pub seq_no: u64,
    /// As the API shows it.
    pub detector: Value,
    /// Who wrote it, when security is on: it searches with the roles of this user.
    pub user: Option<User>,
    /// When it began to look at what it looks at now: what it learnt before is of no use.
    pub since: i64,
    pub job: Option<Job>,
    /// What it does with the documents that come in, and with old ones.
    pub live: Option<Task>,
    pub past: Option<Task>,
}

/// Whether a detector watches documents come in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub enabled: i64,
    /// When it was turned off, if it is.
    pub disabled: Option<i64>,
}

impl Entry {
    /// Which of the two it is.
    #[must_use]
    pub fn purpose(&self) -> Purpose {
        Purpose::of(&self.detector)
    }

    /// Whether it has categories.
    #[must_use]
    pub fn is_parted(&self) -> bool {
        let categories = self.detector["category_field"].as_array();
        categories.is_some_and(|categories| !categories.is_empty())
    }

    /// What it does.
    ///
    /// # Errors
    ///
    /// The file was written by a release that knows more.
    pub fn definition(&self) -> Result<Definition, Refusal> {
        Definition::of(self.purpose(), &self.detector)
    }

    /// When it was turned on, if it is on.
    #[must_use]
    pub fn on_since(&self) -> Option<i64> {
        let job = self.job.as_ref();
        job.filter(|job| job.disabled.is_none())
            .map(|job| job.enabled)
    }

    /// Whether it looks at old documents.
    #[must_use]
    pub fn looks_back(&self) -> bool {
        self.past.as_ref().is_some_and(Task::is_on)
    }

    /// Its job as the API shows it.
    #[must_use]
    pub fn show_job(&self, id: &str) -> Option<Value> {
        let job = self.job.as_ref()?;
        let interval = &self.detector[self.purpose().interval()]["period"];
        let lock = self
            .definition()
            .map_or(0, |detector| detector.interval.millis() / 1000);
        let mut shown = json!({
            "name": id,
            "schedule": {"interval": {
                "start_time": job.enabled, "period": interval["interval"], "unit": interval["unit"]
            }},
            "window_delay": self.detector["window_delay"],
            "enabled": job.disabled.is_none(),
            "enabled_time": job.enabled,
            "last_update_time": job.disabled.unwrap_or(job.enabled),
            "lock_duration_seconds": lock,
            "type": match self.purpose() {
                Purpose::Detect => "AD",
                Purpose::Forecast => "FORECAST",
            },
        });
        if let Some(disabled) = job.disabled {
            shown["disabled_time"] = json!(disabled);
        }
        if let Some(index) = self.detector.get("result_index") {
            shown["result_index"] = index.clone();
        }
        Some(shown)
    }
}

impl Stored {
    /// Puts `entry` in as the newest version of the detector `id`.
    pub fn put(&mut self, id: &str, mut entry: Entry) -> &Entry {
        entry.version += 1;
        entry.seq_no = self.next;
        self.next += 1;
        self.detectors.insert(id.to_owned(), entry);
        &self.detectors[id]
    }

    /// The detector `id`.
    ///
    /// # Errors
    ///
    /// 404 when there is none.
    pub fn get(&self, id: &str) -> Result<&Entry, Refusal> {
        let found = self.detectors.get(id);
        found.ok_or_else(|| Refusal::status(404, format!("Can't find config with id: {id}")))
    }

    /// [`Stored::get`] to change it. What this changes is no new version.
    ///
    /// # Errors
    ///
    /// 404 when there is none.
    pub fn get_mut(&mut self, id: &str) -> Result<&mut Entry, Refusal> {
        let found = self.detectors.get_mut(id);
        found.ok_or_else(|| Refusal::status(404, format!("Can't find config with id: {id}")))
    }

    /// The task `id` that is on, whether of documents that come in or of old ones.
    fn task(&mut self, id: &str) -> Option<&mut Task> {
        let entries = self.detectors.values_mut();
        let mut tasks = entries.flat_map(|entry| entry.live.iter_mut().chain(&mut entry.past));
        tasks.find(|task| task.id == id && task.is_on())
    }
}

/// The stored detectors; none without a file.
///
/// # Errors
///
/// The file cannot be read, or holds something else.
pub fn load(data_dir: &Path, purpose: Purpose) -> io::Result<Stored> {
    let file = file(purpose);
    match atomic_file::read(&data_dir.join(file)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::other(format!("{file} is damaged: {err}"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Stored::default()),
        Err(err) => Err(err),
    }
}

/// Applies `edit` to the detectors, stores them, and answers what `edit` does.
///
/// # Errors
///
/// Those of the file. Inside, those of `edit`, and a 400 when the detectors get too large.
pub fn change<T>(
    node: &Node,
    purpose: Purpose,
    edit: impl FnOnce(&mut Stored) -> Result<T, Refusal>,
) -> io::Result<Result<T, Refusal>> {
    let _file = held(&Detectors::of(node, purpose).file);
    let before = load(&node.data_dir, purpose)?;
    let mut stored = before.clone();
    let answer = match edit(&mut stored) {
        Ok(answer) => answer,
        Err(refusal) => return Ok(Err(refusal)),
    };
    if stored == before {
        return Ok(Ok(answer));
    }
    let bytes = serde_json::to_vec(&stored)?;
    if bytes.len() > MAX_BYTES && stored.detectors.len() > before.detectors.len() {
        let reason = format!(
            "All {}s together would have more than {MAX_BYTES} bytes",
            purpose.noun()
        );
        return Ok(Err(Refusal::bad(reason)));
    }
    let file = file(purpose);
    let (dir, file) = file.split_once('/').unwrap_or(("", file));
    crate::security::store::write_private(&node.data_dir.join(dir), file, &bytes)?;
    Ok(Ok(answer))
}

/// The stored detectors, read where that may block.
///
/// # Errors
///
/// Those of [`load`].
pub async fn read(node: &Arc<Node>, purpose: Purpose) -> Result<Stored, OpenSearchError> {
    let node = Arc::clone(node);
    blocking(move || Ok(load(&node.data_dir, purpose)?)).await
}

/// [`change`] for a request, which publishes it to the cluster.
///
/// # Errors
///
/// Those of [`change`].
pub async fn edit<T: Send + 'static>(
    state: &AppState,
    purpose: Purpose,
    edit: impl FnOnce(&mut Stored) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, OpenSearchError> {
    let node = Arc::clone(&state.node);
    let change = async {
        let answer = blocking(move || Ok(change(&node, purpose, edit)?)).await?;
        answer.map_err(OpenSearchError::from)
    };
    changing_state(state, Detectors::path(purpose), change).await
}

/// Applies `edit` to the task `id`, stores it and publishes it to the cluster, for the job: without a request that would
/// do so. Whether the task was still on.
///
/// # Errors
///
/// The change cannot be stored or published.
pub fn record(
    (engine, node): (&Engine, &Node),
    purpose: Purpose,
    id: &str,
    edit: impl Fn(&mut Task),
) -> Result<bool, String> {
    let mut found = false;
    let mut store = || {
        let changed = change(node, purpose, |stored| {
            let task = stored.task(id);
            found = task.is_some();
            task.into_iter().for_each(&edit);
            Ok(())
        });
        let changed = changed.map_err(|err| err.to_string())?;
        changed.map_err(|refusal| refusal.reason)
    };
    match engine.peers() {
        Some(peers) => peers.change(&mut store)?,
        None => store()?,
    }
    Ok(found)
}

/// [`record`] through `access`.
///
/// # Errors
///
/// Those of [`record`].
pub(super) async fn record_from(
    access: &Access,
    id: String,
    edit: impl Fn(&mut Task) + Send + 'static,
) -> Result<bool, String> {
    let (engine, node) = (Arc::clone(&access.engine), Arc::clone(&access.node));
    let purpose = access.purpose;
    let recorded = blocking(move || Ok(record((&engine, &node), purpose, &id, edit)));
    recorded.await.map_err(|err| err.reason().to_owned())?
}

#[cfg(test)]
mod tests;
