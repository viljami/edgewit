//! A detector that looks at old documents, all in a row, as fast as it can.

use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use edgewit_core::search::now;
use edgewit_detector::{
    definition::{Definition, FEWEST_ROWS},
    entity::Entity,
    learner::Learner,
    model::model_id,
    result::Of,
    row,
    search::{self, MOST_ROWS},
    task::{self, State, Task},
};

use super::{
    access::Access,
    learning::{Empty, Results, judge, rows},
    store,
};
use crate::indices::blocking;

/// How often it stores how far it is.
const SAVE_EVERY: Duration = Duration::from_secs(2);

/// How many entities it looks at, as in OpenSearch.
const MOST_ENTITIES: usize = 1000;

/// Why it ends before its time.
#[derive(Debug)]
enum End {
    /// Somebody stopped it.
    Stopped,
    Failed(String),
}

impl From<crate::internal::Failed> for End {
    fn from(failed: crate::internal::Failed) -> Self {
        Self::Failed(failed.reason)
    }
}

pub(super) struct Past<'a> {
    pub access: &'a Access,
    /// The detector.
    pub id: &'a str,
    pub task: &'a Task,
    pub detector: Definition,
}

impl Past<'_> {
    /// Looks at everything, and stores how it ended.
    ///
    /// # Errors
    ///
    /// Why that could not be stored.
    pub async fn go(&self) -> Result<(), String> {
        let counts = &self.access.detectors().counts;
        let (state, error) = match self.work().await {
            Ok(()) => (State::Finished, None),
            Err(End::Stopped) => {
                counts.past_stopped.fetch_add(1, Ordering::Relaxed);
                return Ok(());
            }
            Err(End::Failed(reason)) => {
                counts.past_failures.fetch_add(1, Ordering::Relaxed);
                (State::Failed, Some(reason))
            }
        };
        self.record(move |task| task.end(state, error.clone(), now()))
            .await
            .map(|_| ())
    }

    async fn work(&self) -> Result<(), End> {
        let node = self.access.node.id.clone();
        self.note(move |task| {
            task.state = State::Running;
            task.node = Some(node.clone());
        })
        .await?;
        let every = self.detector.interval.millis();
        let (from, to) = self.task.range.unwrap_or_default();
        let range = (from - from.rem_euclid(every), to - to.rem_euclid(every));
        let entities = if self.detector.is_parted() {
            self.entities(range).await?.into_iter().map(Some).collect()
        } else {
            vec![None]
        };
        if entities.is_empty() {
            return Err(End::Failed(
                "There is no data in the detection date range".into(),
            ));
        }
        let all = entities.len();
        for (at, entity) in entities.into_iter().enumerate() {
            match self.look(entity.as_ref(), range, (at, all)).await {
                // Others may have more.
                Err(End::Failed(reason)) if all > 1 => {
                    tracing::debug!("the detector [{}] passes over an entity: {reason}", self.id);
                }
                looked => looked?,
            }
        }
        Ok(())
    }

    /// The entities with documents from `start` to before `end`.
    async fn entities(&self, times: (i64, i64)) -> Result<Vec<Entity>, End> {
        let mut entities = Vec::new();
        let mut after = None;
        loop {
            let body = search::entities(&self.detector, times, after.as_ref());
            let answer = self.access.search(&self.detector, &body).await?;
            let (found, next) = row::entities(&self.detector, &answer, times);
            entities.extend(found.into_iter().map(|(entity, _)| entity));
            if next.is_none() || entities.len() >= MOST_ENTITIES {
                entities.truncate(MOST_ENTITIES);
                return Ok(entities);
            }
            after = next;
        }
    }

    /// Looks at the documents of `entity`, the one with the number `at` of `all`.
    async fn look(
        &self,
        entity: Option<&Entity>,
        (start, end): (i64, i64),
        (at, all): (usize, usize),
    ) -> Result<(), End> {
        let answer = self
            .access
            .search(&self.detector, &search::times(&self.detector, entity))
            .await?;
        let every = self.detector.interval.millis();
        let found = search::found_times(&answer)
            .filter(|(oldest, newest)| *oldest < end && *newest >= start);
        let Some((oldest, newest)) = found else {
            return Err(End::Failed(
                "There is no data in the detection date range".into(),
            ));
        };
        let start = start.max(oldest - oldest.rem_euclid(every));
        let end = end.min(newest - newest.rem_euclid(every) + every);
        let fewest = i64::try_from(FEWEST_ROWS).unwrap_or_default();
        if (end - start) / every < fewest {
            return Err(End::Failed(
                "There is not enough data to train model".into(),
            ));
        }
        let mut model = Learner::new(&self.detector, &model_id(&self.task.id, entity));
        let mut saved = Instant::now();
        let mut from = start;
        while from < end {
            let to = end.min(from + MOST_ROWS * every);
            let rows = rows(
                self.access,
                &self.detector,
                entity,
                (from, to),
                Empty::Missing,
            )
            .await?;
            let (detector, id) = (self.detector.clone(), self.id.to_owned());
            let (task, entity) = (self.task.id.clone(), entity.cloned());
            let judged = blocking(move || {
                let id_of_model = entity.as_ref().map(|entity| model_id(&id, Some(entity)));
                let of = Of {
                    detector: &detector,
                    id: Some(&id),
                    entity: entity.as_ref(),
                    model: id_of_model.as_deref(),
                    task: Some(&task),
                };
                let mut results = Results::new();
                judge(&of, &mut model, &rows, false, &mut results);
                Ok((model, results))
            });
            let (next, results) = judged
                .await
                .map_err(|err| End::Failed(err.reason().to_owned()))?;
            model = next;
            self.access.write(&self.detector, results).await?;
            from = to;
            if saved.elapsed() > SAVE_EVERY || from >= end {
                saved = Instant::now();
                let done = task::progress((at, all), (from - start, end - start));
                self.note(move |task| {
                    task.progress = done;
                    task.init = 1.0;
                    task.piece = Some(from);
                })
                .await?;
            }
        }
        Ok(())
    }

    /// Stores how far it is, and ends it when somebody stopped it.
    async fn note(&self, edit: impl Fn(&mut Task) + Send + 'static) -> Result<(), End> {
        let is_on = self
            .record(move |task| {
                edit(task);
                task.updated = now();
            })
            .await
            .map_err(End::Failed)?;
        if is_on { Ok(()) } else { Err(End::Stopped) }
    }

    async fn record(&self, edit: impl Fn(&mut Task) + Send + 'static) -> Result<bool, String> {
        store::record_from(self.access, self.task.id.clone(), edit).await
    }
}
