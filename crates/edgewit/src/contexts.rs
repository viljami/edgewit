//! Open scrolls and points in time (ADR 0034): the shards a search reads, each with the searcher it had when the
//! context opened ([`edgewit_core::search::pinned`]), kept until the keep-alive runs out or the client frees it. A
//! single node keeps them in memory; a restart frees them all.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use edgewit_core::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    search::{Filters, Target, pinned::Pins, request::SearchRequest},
};
use serde_json::Value;

use crate::{cluster::search::FailedShard, error::OpenSearchError};

/// OpenSearch's `search.max_keep_alive` and `point_in_time.max_keep_alive`.
pub const MAX_KEEP_ALIVE: Duration = Duration::from_secs(86_400);

/// OpenSearch's `search.max_open_scroll_context`.
pub const MAX_SCROLLS: usize = 500;

/// OpenSearch's `search.max_open_pit_context`.
pub const MAX_PITS: usize = 300;

const SCROLL_PREFIX: &str = "edgewit-scroll:";
const PIT_PREFIX: &str = "edgewit-pit:";

/// What a scroll needs to fetch its next page.
#[derive(Debug, Clone)]
pub struct Scroll {
    /// The search as parsed, with the `_shard_doc` tie-breaker appended to its sort and no aggregations.
    pub request: SearchRequest,
    /// The sort values of the last hit sent: the next page starts after it.
    pub after: Option<Vec<Value>>,
    /// Whether the client gave a sort: hits show `sort` only then, and without the tie-breaker.
    pub sorted: bool,
}

/// A context whose shards are on the nodes of a cluster (ADR 0094): each node holds a context over its own shards,
/// and the coordinating node that opened it keeps this.
#[derive(Debug, Clone)]
pub struct Held {
    /// The index expression and the body of the search that opened it.
    pub index: String,
    pub body: Vec<u8>,
    /// Each node's context: the node's id and the context's number there.
    pub nodes: Vec<(String, u64)>,
    /// The searched indices by name, for the reduce, and the shards that had no copy to read.
    pub metas: BTreeMap<String, IndexMeta>,
    pub failed: Vec<FailedShard>,
}

/// One open context: the shards it reads and how long it lives.
#[derive(Debug, Clone)]
pub struct Context {
    pub targets: Vec<Target>,
    pub filters: Filters,
    pub pins: Pins,
    pub keep_alive: Duration,
    /// When it opened, in milliseconds since the epoch.
    pub created: u64,
    expires: Instant,
    /// `None` for a point in time.
    pub scroll: Option<Scroll>,
    /// The user who opened it, with security on. Only that user may continue or free a scroll, as OpenSearch's
    /// security plugin checks ("Wrong user in reader context").
    pub owner: Option<String>,
    /// Each target's place among every shard the context reads, for `_shard_doc`, when the context is one node's part
    /// of a context over a cluster; empty when the targets are all of them.
    pub places: Vec<usize>,
    /// The nodes' contexts, when this node coordinates a context over a cluster: `targets` is then empty.
    pub held: Option<Held>,
    /// Whether this is one node's part of a context over a cluster: only the coordinating node lists and frees it.
    pub part: bool,
    /// The indices that the request for a scroll named, on the node that was asked.
    pub asked: String,
}

impl Context {
    /// A context over `targets` with their searchers pinned now.
    #[must_use]
    pub fn open(
        targets: Vec<Target>,
        filters: Filters,
        keep_alive: Duration,
        scroll: Option<Scroll>,
    ) -> Self {
        let pins = targets.iter().map(|(_, shard)| shard.pin()).collect();
        let created = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        Self {
            targets,
            filters,
            pins,
            keep_alive,
            created,
            expires: Instant::now() + keep_alive,
            scroll,
            owner: None,
            places: Vec::new(),
            held: None,
            part: false,
            asked: String::new(),
        }
    }

    /// The names of the indices it reads, on this node or on those that hold its parts.
    #[must_use]
    pub fn indices(&self) -> BTreeSet<&str> {
        let here = self.targets.iter().map(|(meta, _)| &meta.name);
        let held = self.held.iter().flat_map(|held| held.metas.keys());
        here.chain(held).map(String::as_str).collect()
    }
}

/// The open contexts of this node, by id.
#[derive(Debug, Default)]
pub struct Contexts {
    open: Mutex<Open>,
    /// This node's id in a cluster, which every id names so that any node can send a request to its context.
    node: OnceLock<String>,
}

#[derive(Debug, Default)]
struct Open {
    next: u64,
    by_id: HashMap<u64, Context>,
}

impl Open {
    /// Drops the contexts whose keep-alive ran out.
    fn sweep(&mut self) {
        let now = Instant::now();
        self.by_id.retain(|_, context| context.expires > now);
    }

    fn count(&self, scrolls: bool) -> usize {
        self.by_id
            .values()
            .filter(|context| context.scroll.is_some() == scrolls)
            .count()
    }
}

impl Contexts {
    /// The contexts of node `id` of a cluster.
    #[must_use]
    pub fn on_node(id: &str) -> Self {
        let contexts = Self::default();
        contexts.node.get_or_init(|| id.to_owned());
        contexts
    }

    fn encode(&self, prefix: &str, id: u64) -> String {
        match self.node.get() {
            Some(node) => URL_SAFE_NO_PAD.encode(format!("{prefix}{id}@{node}")),
            None => URL_SAFE_NO_PAD.encode(format!("{prefix}{id}")),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Open> {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.sweep();
        open
    }

    /// Keeps `context` and answers its id: a scroll id or a PIT id.
    ///
    /// # Errors
    ///
    /// OpenSearch's 429 when [`MAX_SCROLLS`] scrolls or [`MAX_PITS`] points in time are open.
    pub fn insert(&self, context: Context) -> Result<String, IndexError> {
        let scroll = context.scroll.is_some();
        let mut open = self.lock();
        let (limit, what, setting) = if scroll {
            (MAX_SCROLLS, "scroll", "search.max_open_scroll_context")
        } else {
            (MAX_PITS, "Point In Time", "search.max_open_pit_context")
        };
        if open.count(scroll) >= limit {
            return Err(IndexError::of(
                ErrorKind::RejectedExecutionException,
                format!(
                    "Trying to create too many {what} contexts. Must be less than or equal to: [{limit}]. This limit \
                     can be set by changing the [{setting}] setting."
                ),
            ));
        }
        open.next += 1;
        let id = open.next;
        open.by_id.insert(id, context);
        Ok(self.encode(if scroll { SCROLL_PREFIX } else { PIT_PREFIX }, id))
    }

    /// The context `id` names, with its keep-alive renewed: to `keep_alive` when given, else to its own.
    pub fn touch(&self, id: u64, keep_alive: Option<Duration>) -> Option<Context> {
        let mut open = self.lock();
        let context = open.by_id.get_mut(&id)?;
        if let Some(keep_alive) = keep_alive {
            context.keep_alive = keep_alive;
        }
        context.expires = Instant::now() + context.keep_alive;
        Some(context.clone())
    }

    /// Whether `user` may use context `id`: it has no owner, `user` opened it, or it is not open (the caller then
    /// answers that it is missing).
    #[must_use]
    pub fn belongs_to(&self, id: u64, user: Option<&str>) -> bool {
        self.lock()
            .by_id
            .get(&id)
            .is_none_or(|context| context.owner.is_none() || context.owner.as_deref() == user)
    }

    /// The context `id`, if it is open, without renewing it.
    #[must_use]
    pub fn get(&self, id: u64) -> Option<Context> {
        self.lock().by_id.get(&id).cloned()
    }

    /// Records where scroll `id` stopped.
    pub fn advance(&self, id: u64, after: Option<Vec<Value>>) {
        if let Some(scroll) = self
            .lock()
            .by_id
            .get_mut(&id)
            .and_then(|context| context.scroll.as_mut())
        {
            scroll.after = after;
        }
    }

    /// Frees context `id`, answering it if it was open.
    pub fn remove(&self, id: u64) -> Option<Context> {
        self.lock().by_id.remove(&id)
    }

    /// Frees every scroll, or every point in time, that `user` may use ([`Self::belongs_to`]), answering their ids and
    /// contexts.
    pub fn remove_all(&self, scrolls: bool, user: Option<&str>) -> Vec<(String, Context)> {
        let mut open = self.lock();
        let ids: Vec<u64> = open
            .by_id
            .iter()
            .filter(|(_, context)| context.scroll.is_some() == scrolls && !context.part)
            .filter(|(_, context)| context.owner.is_none() || context.owner.as_deref() == user)
            .map(|(id, _)| *id)
            .collect();
        let prefix = if scrolls { SCROLL_PREFIX } else { PIT_PREFIX };
        let mut removed: Vec<(String, Context)> = ids
            .into_iter()
            .filter_map(|id| Some((self.encode(prefix, id), open.by_id.remove(&id)?)))
            .collect();
        removed.sort_by_key(|(_, context)| context.created);
        removed
    }

    /// Every open point in time and part of one with its number, and its id unless it is a part, oldest first.
    pub fn pinned(&self) -> Vec<(u64, Option<String>, Context)> {
        let open = self.lock();
        let contexts = open.by_id.iter();
        let mut pinned: Vec<(u64, Option<String>, Context)> = contexts
            .filter(|(_, context)| context.scroll.is_none())
            .map(|(number, context)| {
                let id = (!context.part).then(|| self.encode(PIT_PREFIX, *number));
                (*number, id, context.clone())
            })
            .collect();
        pinned.sort_by_key(|(number, ..)| *number);
        pinned
    }

    /// The open points in time with their ids, oldest first.
    pub fn pits(&self) -> Vec<(String, Context)> {
        let open = self.lock();
        let mut pits: Vec<(u64, Context)> = open
            .by_id
            .iter()
            .filter(|(_, context)| context.scroll.is_none() && !context.part)
            .map(|(id, context)| (*id, context.clone()))
            .collect();
        pits.sort_by_key(|(id, _)| *id);
        pits.into_iter()
            .map(|(id, context)| (self.encode(PIT_PREFIX, id), context))
            .collect()
    }
}

fn decode(prefix: &str, id: &str) -> Option<u64> {
    let bytes = URL_SAFE_NO_PAD.decode(id.trim_end_matches('=')).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let rest = text.strip_prefix(prefix)?;
    rest.split_once('@')
        .map_or(rest, |(number, _)| number)
        .parse()
        .ok()
}

/// The node of a cluster that holds the context `id` names, if it names one.
#[must_use]
pub fn node_of(id: &str) -> Option<String> {
    let bytes = URL_SAFE_NO_PAD.decode(id.trim_end_matches('=')).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let (_, node) = text.split_once('@')?;
    Some(node.to_owned())
}

/// OpenSearch's 403 for a scroll another user opened, recorded as `MISSING_PRIVILEGES` for the scroll action as the
/// security plugin records it (ADR 0076).
#[must_use]
pub fn wrong_user() -> OpenSearchError {
    crate::security::audit::missing_privileges("indices:data/read/scroll", "");
    OpenSearchError::security("Wrong user in reader context")
}

/// The context number in a scroll id.
///
/// # Errors
///
/// OpenSearch's 400 "Cannot parse scroll id".
pub fn scroll_id(id: &str) -> Result<u64, IndexError> {
    decode(SCROLL_PREFIX, id).ok_or_else(|| IndexError::illegal_argument("Cannot parse scroll id"))
}

/// The context number in a PIT id.
///
/// # Errors
///
/// OpenSearch's 400 "invalid id".
pub fn pit_id(id: &str) -> Result<u64, IndexError> {
    decode(PIT_PREFIX, id)
        .ok_or_else(|| IndexError::illegal_argument(format!("invalid id: [{id}]")))
}

/// The error for a context that expired or was freed.
#[must_use]
pub fn missing(id: u64) -> IndexError {
    IndexError::of(
        ErrorKind::SearchContextMissingException,
        format!("No search context found for id [{id}]"),
    )
    .on_no_shard()
}

/// Checks a keep-alive against [`MAX_KEEP_ALIVE`], with OpenSearch's message naming `setting`.
///
/// # Errors
///
/// A 400 `illegal_argument_exception` when it is longer.
pub fn check_keep_alive(
    keep_alive: Duration,
    value: &str,
    setting: &str,
) -> Result<(), IndexError> {
    if keep_alive > MAX_KEEP_ALIVE {
        return Err(IndexError::illegal_argument(format!(
            "Keep alive for request ({value}) is too large. It must be less than (1d). This limit can be set by \
             changing the [{setting}] cluster level setting."
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
