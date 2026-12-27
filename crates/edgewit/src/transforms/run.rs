//! One run of a transform, as the user who wrote it: over the whole source, or over the buckets that have new documents.

use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use axum::{Router, http::Method};
use edgewit_core::{catalog::IndexMeta, id, search::now};
use edgewit_security::user::User;
use edgewit_transform::{
    changed::{self, Made},
    definition::Definition,
    page,
    state::{News, State, Status, news},
    target,
};
use serde_json::{Value, json};

use super::{
    source::{self, NO_INDEX},
    store::{self, Entry},
};
use crate::{
    forward::run::Source,
    indices::blocking,
    internal::{Failed, as_user, send_with},
    sm_jobs::encode,
};

/// How often a run that goes on stores how far it is.
const SAVE_EVERY: Duration = Duration::from_secs(5);

/// How long to wait before a request that failed for a while is sent again.
const WAITS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(9),
];

/// Why a run ends before its time.
#[derive(Debug)]
enum End {
    /// Somebody stopped, changed or deleted the transform.
    Stopped,
    Failed(String),
}

impl From<String> for End {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

pub(super) struct Run<'a> {
    source: &'a Source,
    api: &'a Router,
    id: String,
    transform: Definition,
    user: Option<User>,
    /// The number of the transform's last change, by which this run knows that it still is the same.
    seq_no: u64,
    state: State,
    /// The fields of the target that are times.
    dates: BTreeSet<String>,
    saved: Instant,
}

impl<'a> Run<'a> {
    pub fn new(
        source: &'a Source,
        api: &'a Router,
        id: String,
        (entry, transform): (Entry, Definition),
    ) -> Self {
        Self {
            source,
            api,
            id,
            transform,
            user: entry.user,
            seq_no: entry.seq_no,
            state: entry.state,
            dates: BTreeSet::new(),
            saved: Instant::now(),
        }
    }

    /// Runs it, and stores what came of it.
    ///
    /// # Errors
    ///
    /// Why that could not be stored.
    pub async fn go(mut self) -> Result<(), String> {
        match self.work().await {
            Ok(()) => self.state.finish(now()),
            Err(End::Stopped) => return Ok(()),
            Err(End::Failed(reason)) => {
                tracing::warn!("the transform [{}] failed: {reason}", self.id);
                self.state.fail(reason, now());
            }
        }
        self.save().await.map(|_| ())
    }

    async fn work(&mut self) -> Result<(), End> {
        if self.state.metadata_id.is_none() {
            self.state.metadata_id = Some(id::generate().map_err(|err| err.to_string())?);
        }
        let indices = self.indices()?;
        self.dates = target::dates(&self.transform, &indices[0].mappings);
        if !self.transform.continuous {
            return self.whole().await;
        }
        let began = now();
        let newest = source::newest(self.api, &indices).await;
        let newest = newest.map_err(|failed| {
            format!(
                "Failed to get the shards in the source indices: {}",
                failed.reason
            )
        })?;
        if let Some(done) = &self.state.done {
            let found = news(done, &newest);
            for news in found {
                self.changed(news).await?;
            }
            self.state.until = Some((newest, began));
            return Ok(());
        }
        // The first run. When it goes on after a break, what came meanwhile is left to the next one.
        if self.state.until.is_none() {
            self.state.until = Some((newest, began));
        }
        self.whole().await
    }

    /// The indices of the source, whose documents can be grouped.
    fn indices(&self) -> Result<Vec<IndexMeta>, String> {
        let indices = source::indices(&self.source.engine, &self.transform.source_index);
        let issues = if indices.is_empty() {
            vec![NO_INDEX.to_owned()]
        } else {
            source::issues(&self.transform, &indices)
        };
        if issues.is_empty() {
            return Ok(indices);
        }
        Err(format!("Failed validation - [{}]", issues.join(", ")))
    }

    /// Makes the documents of all buckets, from where the run before ended.
    async fn whole(&mut self) -> Result<(), End> {
        let path = source::search_path(&self.transform.source_index, None);
        let query = self.transform.query.clone();
        loop {
            let after = self.state.after_key.clone();
            let size = self.transform.page_size;
            let (buckets, after) = self.page(&path, &query, size, after, true).await?;
            self.state.stats.pages_processed += 1;
            self.write(&buckets).await?;
            self.state.after_key = after;
            if self.state.after_key.is_none() {
                return Ok(());
            }
            self.go_on().await?;
        }
    }

    /// Makes the documents of the buckets anew that have new documents of a shard.
    async fn changed(&mut self, news: News<'_>) -> Result<(), End> {
        let path = source::search_path(news.index, Some(news.shard));
        let query = changed::written(&self.transform, news.after, news.until);
        let size = changed::page_size(&self.transform);
        let mut made = Made::default();
        let mut after = None;
        loop {
            let (buckets, next) = self.page(&path, &query, size, after, false).await?;
            self.state.stats.pages_processed += 1;
            let keys = made.take_new(buckets);
            if !keys.is_empty() {
                self.make(&keys).await?;
            }
            if next.is_none() {
                return Ok(());
            }
            after = next;
            self.go_on().await?;
        }
    }

    /// Makes the documents of the buckets `keys` anew.
    async fn make(&mut self, keys: &[Value]) -> Result<(), End> {
        let path = source::search_path(&self.transform.source_index, None);
        let query = changed::in_buckets(&self.transform, keys, &self.dates);
        let size = self.transform.page_size;
        let mut after = None;
        loop {
            let (mut buckets, next) = self.page(&path, &query, size, after, true).await?;
            buckets.retain(|bucket| keys.contains(&bucket["key"]));
            self.write(&buckets).await?;
            if next.is_none() {
                return Ok(());
            }
            after = next;
        }
    }

    /// One page of buckets, and the key to go on after.
    async fn page(
        &mut self,
        path: &str,
        query: &Value,
        mut size: u32,
        after: Option<Value>,
        with: bool,
    ) -> Result<(Vec<Value>, Option<Value>), End> {
        loop {
            let body = page::search(&self.transform, query, size, after.as_ref(), with);
            match self.ask(Method::POST, path, &body).await {
                Ok(mut answer) => {
                    self.state.stats.search_time_in_millis += answer["took"].as_u64().unwrap_or(0);
                    return Ok(page::buckets(&mut answer));
                }
                // As OpenSearch does: smaller pages, until one fits.
                Err(failed) if size > 1 && failed.reason.contains("too many buckets") => size /= 2,
                Err(failed) => {
                    let reason = failed.reason;
                    let reason = format!("Failed to search data in source indices: {reason}");
                    return Err(End::Failed(reason));
                }
            }
        }
    }

    /// Writes the documents of `buckets`.
    async fn write(&mut self, buckets: &[Value]) -> Result<(), End> {
        if buckets.is_empty() {
            return Ok(());
        }
        let failed = |reason: &str| End::Failed(format!("Failed to index the documents: {reason}"));
        self.create_target()
            .await
            .map_err(|err| failed(&err.reason))?;
        let mut lines = String::new();
        for bucket in buckets {
            let id = page::document_id(&self.transform, &self.id, bucket);
            let document = page::document(&self.transform, bucket, &self.dates, Some(&self.id));
            let action = json!({"index": {"_index": self.transform.target_index, "_id": id}});
            lines.extend([
                action.to_string(),
                "\n".into(),
                document.to_string(),
                "\n".into(),
            ]);
            self.state.stats.documents_processed += page::count(bucket);
        }
        let answer = self.ask(Method::POST, "/_bulk", &json!(lines)).await;
        let answer = answer.map_err(|err| failed(&err.reason))?;
        let refused = answer["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|item| item["index"]["error"]["reason"].as_str());
        if let Some(reason) = refused {
            return Err(failed(reason));
        }
        self.state.stats.documents_indexed += buckets.len() as u64;
        self.state.stats.index_time_in_millis += answer["took"].as_u64().unwrap_or(0);
        Ok(())
    }

    /// Creates the target index when it is not there.
    async fn create_target(&self) -> Result<(), Failed> {
        let name = &self.transform.target_index;
        let catalog = self.source.engine.catalog();
        if catalog.resolve(name).is_ok_and(|found| !found.is_empty()) {
            return Ok(());
        }
        let path = format!("/{}", encode(name));
        let created = self
            .ask(Method::PUT, &path, &target::body(&self.dates))
            .await;
        match created {
            // Somebody else was faster.
            Err(failed) if failed.reason.contains("already exists") => Ok(()),
            created => created.map(|_| ()),
        }
    }

    /// Sends a request as the user, again after a while when the cluster cannot answer it now.
    async fn ask(&self, method: Method, path: &str, body: &Value) -> Result<Value, Failed> {
        let mut waits = WAITS.iter();
        loop {
            let user = self.user.as_ref();
            let (api, extensions) = as_user(&self.source.node, self.api, user, "transform")?;
            let answer = send_with(api, method.clone(), path, Some(body), extensions).await;
            match (answer, waits.next()) {
                (Err(failed), Some(wait)) if failed.status == 429 || failed.status == 503 => {
                    tokio::time::sleep(*wait).await;
                }
                (answer, _) => return answer,
            }
        }
    }

    /// Notes between two pages how far the run is, and ends it when somebody stopped the transform.
    async fn go_on(&mut self) -> Result<(), End> {
        if self.saved.elapsed() < SAVE_EVERY {
            return Ok(());
        }
        self.state.status = Status::Started;
        self.state.last_updated_at = now();
        if self.save().await? {
            Ok(())
        } else {
            Err(End::Stopped)
        }
    }

    /// Stores how far the run is. Whether the transform is still the one that runs.
    async fn save(&mut self) -> Result<bool, String> {
        let (source, id) = (self.source.clone(), self.id.clone());
        let (state, seq_no) = (self.state.clone(), self.seq_no);
        let is_over = !self.transform.continuous && state.status == Status::Finished
            || state.status == Status::Failed;
        let recorded = blocking(move || {
            let place = (source.engine.as_ref(), source.node.as_ref());
            Ok(store::record(place, (&id, seq_no), &state, is_over))
        });
        let seq_no = recorded
            .await
            .map_err(|_| "it cannot be written".to_owned())??;
        self.saved = Instant::now();
        self.seq_no = seq_no.unwrap_or(self.seq_no);
        Ok(seq_no.is_some())
    }
}
