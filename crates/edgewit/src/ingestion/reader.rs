//! Reads one partition of a stream into one shard, for as long as the index asks for it.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    ingestion::{Next, Position},
    settings::{Level, ingestion::Start},
};
use edgewit_kafka::Error;

use super::{
    batch::{self, Stuck},
    source::{Consumer, Fetched, Record},
    status::{Counts, End, Poller, Status},
};
use crate::{
    cluster::{Cluster, ingestion as copies},
    ingest::Ingest,
    node::Node,
    shutdown,
    workload::busy,
};

/// How long a reader waits before it looks again for a partition that it did not find.
const RECONNECT: Duration = Duration::from_secs(10);

/// How long a reader waits before it tries a message again.
const RETRY: Duration = Duration::from_secs(2);

/// How often a reader that is paused looks whether its index still asks for it.
const LOOKS: Duration = Duration::from_millis(500);

/// The longest a broker is asked to wait for a message, so that the reader soon hears what it is told.
const LONGEST_WAIT: Duration = Duration::from_secs(5);

/// How often a reader keeps how far it has read. What it reads again after a crash changes nothing.
const KEEPS: Duration = Duration::from_secs(10);

/// What all readers of a node share.
#[derive(Debug, Clone)]
pub(super) struct Shared {
    pub engine: Arc<Engine>,
    pub ingest: Ingest,
    pub node: Arc<Node>,
    /// `None` on a single node.
    pub cluster: Option<Arc<Cluster>>,
}

impl Shared {
    /// Whether `meta` or the node takes no writes now.
    pub(super) fn is_blocked(&self, meta: &IndexMeta) -> bool {
        is_blocked(&self.node, meta)
    }

    /// Whether shard `number` of `meta`, as the index is now, is to have a reader on this node.
    pub(super) fn wants(&self, meta: &IndexMeta, number: u32) -> bool {
        meta.settings.ingestion.is_on() && !meta.closed && self.engine.is_local(&meta.uuid, number)
    }
}

/// Whether `meta` or its `node` takes no writes now.
pub(super) fn is_blocked(node: &Node, meta: &IndexMeta) -> bool {
    node.settings.guards().blocked() || meta.settings.allow(&meta.name, Level::Write).is_err()
}

pub(super) struct Reader {
    pub shared: Shared,
    /// The index as it was when the reader last looked.
    pub meta: IndexMeta,
    pub shard: u32,
    pub status: Arc<Status>,
    consumer: Option<Consumer>,
    /// How far it has read as its shard keeps it, and since when.
    kept: (Option<Position>, Instant),
}

impl Reader {
    pub(super) fn new(shared: Shared, meta: IndexMeta, number: u32, status: Arc<Status>) -> Self {
        Self {
            shared,
            meta,
            shard: number,
            status,
            consumer: None,
            kept: (None, Instant::now()),
        }
    }

    /// Reads until the index is closed or gone, or no longer asks for it.
    pub(super) async fn run(mut self) {
        while self.looks() {
            if self.status.lock().position.is_none() {
                self.begin().await;
            } else if self.is_paused() {
                self.status.is(Poller::Paused);
                self.keep().await;
                self.rest(LOOKS).await;
            } else {
                self.read().await;
            }
        }
        self.keep().await;
    }

    /// Looks at the index as it is now. Returns whether it still asks for the reader.
    fn looks(&mut self) -> bool {
        let meta = self.shared.engine.catalog().get(&self.meta.name);
        let same = meta.filter(|meta| meta.uuid == self.meta.uuid);
        let Some(meta) = same.filter(|meta| self.shared.wants(meta, self.shard)) else {
            return false;
        };
        let old = self.meta.settings.ingestion.params();
        if !meta.settings.ingestion.params().eq(old) {
            self.consumer = None;
        }
        if meta.ingestion_resumed.times != self.meta.ingestion_resumed.times {
            self.status.lock().is_stuck = false;
        }
        self.meta = meta;
        true
    }

    fn is_paused(&self) -> bool {
        self.meta.ingestion_paused
            || self.status.lock().is_stuck
            || self.shared.is_blocked(&self.meta)
    }

    /// Where it is told to go, when it did not go there yet, and the time it was told so.
    fn place_to_go(&self) -> Option<(u64, Start)> {
        let inner = self.status.lock();
        let done = inner
            .position
            .as_ref()
            .map_or(0, |position| position.resumed);
        self.meta.ingestion_resumed.place(self.shard, done)
    }

    /// Waits, but not longer than until the reader is told something.
    async fn rest(&self, time: Duration) {
        // That the time passes is what it waits for.
        _ = tokio::time::timeout(time, self.status.wake.notified()).await;
    }

    /// Finds the partition, and where to start in it.
    async fn begin(&mut self) {
        let (engine, meta, shard) = self.place();
        // Its directory is there from now on, to keep the position in.
        let kept = blocking(move || {
            engine.shard_of(&meta, shard)?;
            engine.position(&meta, shard).map_err(Into::into)
        })
        .await;
        let kept = match kept {
            Ok(kept) => kept,
            Err(error) => {
                self.warn("cannot be opened", &error.reason);
                self.rest(RETRY).await;
                return;
            }
        };
        self.kept.0.clone_from(&kept);
        if !self.connects().await {
            return;
        }
        if let Some(kept) = kept {
            self.status.lock().position = Some(kept);
            return;
        }
        if let Some((told, start)) = self.place_to_go() {
            self.start_at(start, told).await;
            return;
        }
        match self.meta.settings.ingestion.start() {
            Ok(start) => self.start_at(start, 0).await,
            Err(error) => {
                self.fails(&error.reason);
                self.rest(RECONNECT).await;
            }
        }
    }

    /// Whether there is a consumer, now that there was one to be.
    async fn connects(&mut self) -> bool {
        if self.consumer.is_some() {
            return true;
        }
        let client = format!(
            "{}-{}-{}",
            self.shared.node.name, self.meta.name, self.shard
        );
        let kept = self.kept.0.as_ref();
        let part = kept.and_then(|position| position.part.as_deref());
        let ingestion = &self.meta.settings.ingestion;
        match Consumer::connect(ingestion, self.shard, part, client).await {
            Ok(consumer) => {
                self.consumer = Some(consumer);
                true
            }
            Err(error) => {
                self.fails(&error);
                self.rest(RECONNECT).await;
                false
            }
        }
    }

    /// Goes to where `start` is, as told at the time `told`.
    async fn start_at(&mut self, start: Start, told: u64) {
        let Some(consumer) = &mut self.consumer else {
            return;
        };
        match consumer.find(start).await {
            Ok(next) => {
                let part = consumer.part().map(str::to_owned);
                self.status.lock().position = Some(Position {
                    resumed: told,
                    part,
                    ..Position::before(next)
                });
            }
            Err(error) => {
                self.lost(&error).await;
                return;
            }
        }
        // Nothing is read before every copy knows where: one that takes over without a place would start anew.
        while !self.keep().await && self.looks() {
            self.rest(RETRY).await;
        }
    }

    /// Reads what comes next, and writes it.
    async fn read(&mut self) {
        if !self.connects().await {
            return;
        }
        if let Some((told, start)) = self.place_to_go() {
            self.start_at(start, told).await;
            return;
        }
        self.status.is(Poller::Polling);
        let position = self.status.lock().position.clone();
        let wait = self.meta.settings.ingestion.poll_timeout();
        let (Some(position), Some(consumer)) = (position, &mut self.consumer) else {
            return;
        };
        match consumer.fetch(&position.next, wait.min(LONGEST_WAIT)).await {
            Ok(fetched) => self.takes(fetched).await,
            Err(Error::OutOfRange) => self.is_out_of_range(position).await,
            Err(error) => self.lost(&error).await,
        }
    }

    /// Forgets the consumer, whose connection is of no more use.
    async fn lost(&mut self, error: &Error) {
        self.consumer = None;
        self.fails(error);
        // The next broker may answer at once, but one that refuses should not be asked without end.
        self.rest(RETRY).await;
    }

    /// Goes on where the source says, or stops when it does not say.
    async fn is_out_of_range(&mut self, position: Position) {
        let Position { next, resumed, .. } = position;
        let offset = match next {
            Next::Offset(offset) => format!(" [{offset}]"),
            _ => String::new(),
        };
        self.fails(&format!("the partition does not have offset{offset}"));
        let reset = self.meta.settings.ingestion.param("auto.offset.reset");
        match reset.map(str::to_lowercase).as_deref() {
            Some("earliest") => self.start_at(Start::Earliest, resumed).await,
            Some("latest") => self.start_at(Start::Latest, resumed).await,
            _ => self.status.lock().is_stuck = true,
        }
    }

    /// Writes what was fetched, a batch at a time.
    async fn takes(&mut self, fetched: Fetched) {
        let Fetched { records, next, end } = fetched;
        let is_behind = !records.is_empty();
        self.status.lock().end = Some(match end {
            End::Unknown { .. } if is_behind => End::Unknown { is_behind },
            end => end,
        });
        self.status.count(&Counts {
            polled: u64::try_from(records.len()).unwrap_or(u64::MAX),
            ..Counts::default()
        });
        let records: Arc<[Record]> = records.into();
        let mut done = 0;
        let mut tries = 0;
        while done < records.len() {
            if !self.looks() || self.is_paused() || self.place_to_go().is_some() {
                return;
            }
            self.status.is(Poller::Processing);
            let upto = done
                .saturating_add(self.meta.settings.ingestion.batch())
                .min(records.len());
            let taken = self.write(&records, done..upto, tries).await;
            self.status.count(&taken.counts);
            if let Some(last) = (done + taken.count)
                .checked_sub(1)
                .filter(|_| taken.count > 0)
            {
                let mut inner = self.status.lock();
                if let Some(position) = &mut inner.position {
                    position.next = records[last].next.clone();
                    position.last.clone_from(&records[last].number);
                }
                inner.taken = records[last].timestamp;
            }
            done += taken.count;
            tries = if taken.count > 0 { 0 } else { tries };
            match taken.stuck {
                None => {}
                Some(Stuck::Retry(error)) => {
                    self.warn(
                        "could not write a message, and tries it again",
                        &error.reason,
                    );
                    tries += 1;
                    self.rest(RETRY).await;
                }
                Some(Stuck::Unreadable(error)) => {
                    self.warn("stops at a message that it cannot read", &error.reason);
                    self.status.lock().is_stuck = true;
                    return;
                }
            }
            if self.kept.1.elapsed() >= KEEPS {
                self.keep().await;
            }
        }
        {
            let mut inner = self.status.lock();
            inner.end = Some(end);
            // It may be past marks that are no messages.
            if let Some(position) = &mut inner.position {
                position.next = next;
            }
        }
        if self.kept.1.elapsed() >= KEEPS {
            self.keep().await;
        }
    }

    /// Writes those of `records` in `range`.
    async fn write(
        &self,
        records: &Arc<[Record]>,
        range: std::ops::Range<usize>,
        tries: u32,
    ) -> batch::Taken {
        let (engine, meta, shard) = self.place();
        let ingest = self.shared.ingest.clone();
        let records = Arc::clone(records);
        let written = tokio::task::spawn_blocking(move || {
            if let Err(error) = busy::refuse_write() {
                return batch::Taken {
                    stuck: Some(Stuck::Retry(error)),
                    ..batch::Taken::default()
                };
            }
            batch::take((&engine, &ingest), (&meta, shard), &records[range], tries)
        });
        match written.await {
            Ok(taken) => taken,
            Err(failed) => shutdown::resume(failed).await,
        }
    }

    /// Has the copies of the shard keep how far it has read, if it has read on. Returns whether they do.
    async fn keep(&mut self) -> bool {
        let position = self.status.lock().position.clone();
        self.kept.1 = Instant::now();
        let Some(position) = position.filter(|position| Some(position) != self.kept.0.as_ref())
        else {
            return true;
        };
        let (engine, meta, shard) = self.place();
        let keeps = position.clone();
        let kept = blocking(move || {
            let kept = engine.keep_position(&meta, shard, &keeps);
            kept.map_err(Into::into)
        });
        if let Err(error) = kept.await {
            self.warn("could not keep how far it has read", &error.reason);
            return false;
        }
        if let Some(cluster) = &self.shared.cluster
            && !copies::keep(cluster, &self.meta.uuid, self.shard, &position).await
        {
            return false;
        }
        self.kept.0 = Some(position);
        true
    }

    /// What to write to.
    fn place(&self) -> (Arc<Engine>, IndexMeta, u32) {
        (
            Arc::clone(&self.shared.engine),
            self.meta.clone(),
            self.shard,
        )
    }

    /// Counts a failure of the source, and tells of it.
    fn fails(&self, why: &dyn std::fmt::Display) {
        self.status.count(&Counts {
            consumer_errors: 1,
            ..Counts::default()
        });
        self.warn("cannot read its partition", why);
    }

    fn warn(&self, what: &str, why: &dyn std::fmt::Display) {
        tracing::warn!(
            "stream of index [{}] shard [{}] {what}: {why}",
            self.meta.name,
            self.shard
        );
    }
}

/// Runs `work`, which waits for the disk, outside the runtime's own threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, edgewit_core::error::IndexError> + Send + 'static,
) -> Result<T, edgewit_core::error::IndexError> {
    match tokio::task::spawn_blocking(work).await {
        Ok(done) => done,
        Err(failed) => shutdown::resume(failed).await,
    }
}
