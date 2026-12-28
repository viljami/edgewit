//! The transforms, kept in `<data_dir>/_transform/transforms.json`, replaced atomically on every change and published
//! to the cluster. Each has the user it reads and writes as, so only this process's user may read the directory.

use std::{
    collections::BTreeMap,
    io,
    path::Path,
    sync::{Arc, PoisonError},
};

use edgewit_core::{atomic_file, engine::Engine, error::IndexError};
use edgewit_security::user::User;
use edgewit_transform::{Refusal, definition::Definition, state::State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{error::OpenSearchError, indices::blocking, ism::teams::Keeper, node::Node};

/// The file, below `data_dir`.
pub const FILE: &str = "_transform/transforms.json";

/// The most bytes that all transforms have together: the job reads them every second.
const MAX_BYTES: usize = 10 * 1024 * 1024;

/// All transforms by their ids.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stored {
    /// The number of the next change.
    pub next: u64,
    pub transforms: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub version: u64,
    pub seq_no: u64,
    /// As the API shows it.
    pub transform: Value,
    pub state: State,
    /// Who wrote it, when security is on: it reads and writes with the roles of this user.
    pub user: Option<User>,
}

impl Entry {
    /// The backend roles of who wrote it.
    #[must_use]
    pub fn owners(&self) -> Option<&[String]> {
        self.user.as_ref().map(|user| user.backend_roles.as_slice())
    }

    /// What it does.
    ///
    /// # Errors
    ///
    /// The file was written by a release that knows more.
    pub fn definition(&self) -> Result<Definition, Refusal> {
        Definition::parse(&json!({"transform": self.transform}), 0)
    }

    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.transform["enabled"] == true
    }

    /// Turns it on or off at `now`.
    pub fn enable(&mut self, enabled: bool, now: i64) {
        self.transform["enabled"] = json!(enabled);
        self.transform["enabled_at"] = if enabled { json!(now) } else { Value::Null };
        self.transform["updated_at"] = json!(now);
    }

    /// As the API shows it.
    #[must_use]
    pub fn show(&self, id: &str) -> Value {
        json!({
            "_id": id,
            "_version": self.version,
            "_seq_no": self.seq_no,
            "_primary_term": 1,
            "transform": self.transform,
        })
    }
}

/// What `keeper` refused, as a transform's refusal.
fn forbidden(error: IndexError) -> Refusal {
    Refusal {
        status: 403,
        kind: "index_management_exception",
        reason: error.reason,
    }
}

impl Stored {
    /// Puts `entry` in as the newest version of the transform `id`.
    pub fn put(&mut self, id: &str, mut entry: Entry) -> &Entry {
        entry.version += 1;
        entry.seq_no = self.next;
        self.next += 1;
        self.transforms.insert(id.to_owned(), entry);
        &self.transforms[id]
    }

    /// Gives `entry`, the transform `id`, a new `state`, and turns it off when it `is_over`. Its last number then:
    /// OpenSearch writes the transform again for the id of its state, and for turning it off.
    fn finish(&mut self, id: &str, mut entry: Entry, state: State, is_over: bool) -> u64 {
        let now = state.last_updated_at;
        entry.state = state;
        let metadata_id = json!(entry.state.metadata_id);
        if entry.transform["metadata_id"] != metadata_id {
            entry.transform["metadata_id"] = metadata_id;
            entry.transform["updated_at"] = json!(now);
            entry = self.put(id, entry).clone();
        }
        if is_over {
            entry.enable(false, now);
            entry = self.put(id, entry).clone();
        }
        let seq_no = entry.seq_no;
        self.transforms.insert(id.to_owned(), entry);
        seq_no
    }

    /// Leaves in what lists show to the user of `keeper`.
    pub(crate) fn narrow(&mut self, keeper: &Keeper) {
        self.transforms
            .retain(|_, entry| keeper.may_use(entry.owners()));
    }

    /// The transform `id`, for the user of `keeper`.
    ///
    /// # Errors
    ///
    /// 404 when there is none, 403 when it belongs to another team.
    pub(crate) fn used_by(&self, keeper: &Keeper, id: &str) -> Result<&Entry, Refusal> {
        let entry = self.get(id)?;
        keeper
            .check_use("transform", id, entry.owners())
            .map_err(forbidden)?;
        Ok(entry)
    }

    /// The transform `id`.
    ///
    /// # Errors
    ///
    /// 404 when there is none.
    pub fn get(&self, id: &str) -> Result<&Entry, Refusal> {
        let found = self.transforms.get(id);
        found.ok_or_else(|| Refusal::status(404, "Transform not found"))
    }
}

/// The stored transforms; none without a file.
///
/// # Errors
///
/// The file cannot be read, or holds something else.
pub fn load(data_dir: &Path) -> io::Result<Stored> {
    match atomic_file::read(&data_dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::other(format!("{FILE} is damaged: {err}"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Stored::default()),
        Err(err) => Err(err),
    }
}

/// Applies `edit` to the transforms, stores them, and answers what `edit` does.
///
/// # Errors
///
/// Those of the file. Inside, those of `edit`, and a 400 when the transforms get too large.
pub fn change<T>(
    node: &Node,
    edit: impl FnOnce(&mut Stored) -> Result<T, Refusal>,
) -> io::Result<Result<T, Refusal>> {
    let file = node.transforms.file.lock();
    let _file = file.unwrap_or_else(PoisonError::into_inner);
    let mut stored = load(&node.data_dir)?;
    let before = serde_json::to_vec(&stored)?;
    let answer = match edit(&mut stored) {
        Ok(answer) => answer,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let bytes = serde_json::to_vec(&stored)?;
    if bytes == before {
        return Ok(Ok(answer));
    }
    if bytes.len() > MAX_BYTES.max(before.len()) {
        let reason = format!("All transforms together would have more than {MAX_BYTES} bytes");
        return Ok(Err(Refusal::bad(reason)));
    }
    let (dir, file) = FILE.split_once('/').unwrap_or(("", FILE));
    crate::security::store::write_private(&node.data_dir.join(dir), file, &bytes)?;
    Ok(Ok(answer))
}

/// The stored transforms, read where that may block.
///
/// # Errors
///
/// Those of [`load`].
pub async fn read(node: &Arc<Node>) -> Result<Stored, OpenSearchError> {
    let node = Arc::clone(node);
    blocking(move || Ok(load(&node.data_dir)?)).await
}

/// [`change`] for a request, which publishes it to the cluster.
///
/// # Errors
///
/// Those of [`change`].
pub async fn edit<T: Send + 'static>(
    node: &Arc<Node>,
    edit: impl FnOnce(&mut Stored) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, OpenSearchError> {
    let node = Arc::clone(node);
    let answer = blocking(move || Ok(change(&node, edit)?)).await?;
    answer.map_err(OpenSearchError::from)
}

/// Stores the `state` of the transform `id` and publishes it to the cluster, for the job: without a request that would
/// do so. With `is_over`, it turns the transform off. The number of the transform's last change then; `None` when it is
/// not there any more, is off, or changed since the number `seq_no`.
///
/// # Errors
///
/// The change cannot be stored or published.
pub fn record(
    (engine, node): (&Engine, &Node),
    (id, seq_no): (&str, u64),
    state: &State,
    is_over: bool,
) -> Result<Option<u64>, String> {
    let mut recorded = None;
    let mut store = || {
        let changed = change(node, |stored| {
            let entry = stored.transforms.get(id);
            let entry = entry.filter(|entry| entry.seq_no == seq_no && entry.is_enabled());
            recorded = entry
                .cloned()
                .map(|entry| stored.finish(id, entry, state.clone(), is_over));
            Ok(())
        });
        let changed = changed.map_err(|err| err.to_string())?;
        changed.map_err(|refusal| refusal.reason)
    };
    match engine.peers() {
        Some(peers) => peers.change(&mut store)?,
        None => store()?,
    }
    Ok(recorded)
}

#[cfg(test)]
mod tests;
