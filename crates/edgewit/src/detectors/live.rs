//! A detector that watches documents come in: at each of its times it looks at the interval before, and at those that it
//! missed. What it knows is in memory, and now and then in an index, from where another node goes on.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use edgewit_core::search::now;
use edgewit_detector::{
    definition::{Definition, FEWEST_ROWS},
    entity::Entity,
    model::{self, Model, model_id},
    result::{NO_DATA, Of},
    row::{self, Row},
    search,
};
use serde_json::{Value, json};

use super::access::Access;
use crate::{indices::blocking, internal::Failed};

/// How often a model is kept in the index. After a crash, it catches up on what came since.
const KEPT_EVERY: i64 = 12 * 60 * 60 * 1000;

/// For how many intervals, and how long at least, a model of an entity without documents stays in memory.
const IDLE: (i64, i64) = (60, 60 * 60 * 1000);

/// How many intervals a detector looks at that it missed. It passes over older ones.
const MOST_MISSED: i64 = 1000;

/// The same for one with categories, which needs a search for each.
const MOST_MISSED_PARTED: i64 = 10;

/// The results of some rows, with their ids.
pub(super) type Results = Vec<(String, Value)>;

/// What a detector knows.
#[derive(Debug, Default)]
pub struct Watch {
    /// [`super::store::Entry::since`] of the detector that the models are of.
    since: i64,
    /// The version of the detector whose rules the models follow.
    version: u64,
    /// The end of the last interval it looked at; 0 at first.
    covered: i64,
    models: HashMap<Option<Entity>, Known>,
}

#[derive(Debug)]
struct Known {
    model: Model,
    /// When it was last kept in the index, and last used.
    kept: i64,
    used: i64,
    _room: Room,
}

/// The memory that a model takes, counted until this is dropped.
#[derive(Debug)]
struct Room {
    used: Arc<AtomicUsize>,
    bytes: usize,
}

impl Room {
    fn new(used: &Arc<AtomicUsize>, bytes: usize) -> Self {
        used.fetch_add(bytes, Ordering::Relaxed);
        Self {
            used: Arc::clone(used),
            bytes,
        }
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        self.used.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// How far a detector is after a look.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Progress {
    /// How many rows the model still needs that needs the fewest.
    pub needs: u64,
    pub error: Option<String>,
}

/// The detector that looks.
pub(super) struct Look<'a> {
    pub access: &'a Access,
    pub id: &'a str,
    pub detector: &'a Definition,
    pub since: i64,
    pub version: u64,
}

impl Look<'_> {
    /// Looks at everything before `end`, the end of an interval.
    pub async fn go(&self, watch: &mut Watch, end: i64) -> Result<Progress, Failed> {
        let every = self.detector.interval.millis();
        if watch.since != self.since {
            watch.models.clear();
            watch.covered = 0;
            watch.since = self.since;
        }
        if watch.version != self.version {
            for known in watch.models.values_mut() {
                known.model.follow(self.detector);
            }
            watch.version = self.version;
        }
        let most = if self.detector.is_parted() {
            MOST_MISSED_PARTED
        } else {
            MOST_MISSED
        };
        let missed = match watch.covered {
            0 => 1,
            covered => (end - covered).div_euclid(every),
        };
        let mut start = end - missed.min(most) * every;
        let mut error = None;
        if self.detector.is_parted() {
            while start < end {
                error = self.look_at_entities(watch, (start, start + every)).await?;
                start += every;
                watch.covered = start;
            }
        } else if start < end {
            let rows = self.rows(None, (start, end)).await?;
            if rows.last().is_some_and(|row| !row.is_whole()) && self.detector.imputation.is_none()
            {
                error = Some(NO_DATA.to_owned());
            }
            self.take(watch, vec![(None, rows)]).await?;
            watch.covered = end;
        }
        let needs = watch.models.values().map(|known| known.model.needs()).min();
        Ok(Progress {
            needs: needs.unwrap_or(FEWEST_ROWS as u64),
            error,
        })
    }

    /// Looks at the interval `times` of each entity. Why it is without some, if it is.
    async fn look_at_entities(
        &self,
        watch: &mut Watch,
        times: (i64, i64),
    ) -> Result<Option<String>, Failed> {
        let mut after = None;
        let mut seen = HashSet::new();
        let mut left_out = 0;
        loop {
            let body = search::entities(self.detector, times, after.as_ref());
            let answer = self.access.search(self.detector, &body).await?;
            let (found, next) = row::entities(self.detector, &answer, times);
            let mut rows = Vec::new();
            let mut new = 0;
            for (entity, row) in found {
                let entity = Some(entity);
                let is_new = !watch.models.contains_key(&entity);
                if is_new && !self.has_room(new) {
                    left_out += 1;
                    continue;
                }
                new += usize::from(is_new);
                seen.insert(entity.clone());
                rows.push((entity, vec![row]));
            }
            self.take(watch, rows).await?;
            after = next;
            if after.is_none() {
                break;
            }
        }
        if self.detector.imputation.is_some() {
            let missing = watch
                .models
                .keys()
                .filter(|entity| !seen.contains(*entity))
                .cloned();
            let row = Row {
                start: times.0,
                end: times.1,
                values: Vec::new(),
            };
            let rows = missing.map(|entity| (entity, vec![row.clone()])).collect();
            self.take(watch, rows).await?;
        }
        self.drop_idle(watch, times.1).await?;
        Ok((left_out > 0).then(|| {
            format!("There is no memory for the models of {left_out} entities, which are left out")
        }))
    }

    /// Whether there is memory for one more model after `new` others.
    fn has_room(&self, new: usize) -> bool {
        let detectors = &self.access.node.detectors;
        let used = detectors.used.load(Ordering::Relaxed);
        let wanted = (new + 1) * model::bytes(self.detector);
        used + wanted <= detectors.budget
    }

    /// The rows of `entity` from `start` to before `end`.
    async fn rows(
        &self,
        entity: Option<&Entity>,
        (start, end): (i64, i64),
    ) -> Result<Vec<Row>, Failed> {
        rows(self.access, self.detector, entity, (start, end)).await
    }

    /// The model of `entity`, which has to look at a row that begins at `start`, and the rows before that it has to see
    /// first: those since it was kept in the index, or those that a new one learns from.
    async fn model(
        &self,
        entity: Option<&Entity>,
        start: i64,
    ) -> Result<(Model, Vec<Row>), Failed> {
        let every = self.detector.interval.millis();
        let id = model_id(self.id, entity);
        let kept = self.access.kept(&id).await?;
        let kept = kept.filter(|kept| kept["since"] == self.since);
        let kept = kept.and_then(|kept| match Model::read(kept["model"].as_str()?) {
            Ok(model) => Some(model),
            Err(reason) => {
                self.access
                    .node
                    .detectors
                    .counts
                    .damaged
                    .fetch_add(1, Ordering::Relaxed);
                tracing::warn!("the model [{id}] cannot be read, a new one is made: {reason}");
                None
            }
        });
        if let Some(mut model) = kept {
            model.follow(self.detector);
            let missed = (start - model.until)
                .div_euclid(every)
                .clamp(0, MOST_MISSED);
            let rows = self.rows(entity, (start - missed * every, start)).await?;
            return Ok((model, rows));
        }
        let wanted = self.detector.history.max(FEWEST_ROWS);
        let span = i64::try_from(wanted).unwrap_or_default() * every;
        let mut rows = self.rows(entity, (start - span, start)).await?;
        if rows.iter().filter(|row| row.is_whole()).count() < FEWEST_ROWS {
            let mut before = self.rows(entity, (start - 2 * span, start - span)).await?;
            before.append(&mut rows);
            rows = before;
        }
        if self.detector.imputation.is_some() {
            let first = rows.iter().position(Row::is_whole);
            rows.drain(..first.unwrap_or(rows.len()));
        }
        Ok((Model::new(self.detector, &id), rows))
    }

    /// Gives the models the `rows` of their entities, and writes what they say.
    async fn take(
        &self,
        watch: &mut Watch,
        rows: Vec<(Option<Entity>, Vec<Row>)>,
    ) -> Result<(), Failed> {
        let mut work = Vec::new();
        for (entity, rows) in rows {
            let Some(first) = rows.first().map(|row| row.start) else {
                continue;
            };
            if let Some(known) = watch.models.remove(&entity) {
                work.push((entity, known, Vec::new(), rows));
            } else {
                let (model, before) = self.model(entity.as_ref(), first).await?;
                let known = Known {
                    model,
                    kept: 0,
                    used: 0,
                    _room: Room::new(
                        &self.access.node.detectors.used,
                        model::bytes(self.detector),
                    ),
                };
                work.push((entity, known, before, rows));
            }
        }
        let (detector, id) = (self.detector.clone(), self.id.to_owned());
        let since = self.since;
        let done = blocking(move || {
            let mut results = Results::new();
            let mut kept = Results::new();
            for (entity, known, before, rows) in &mut work {
                let model_id = model_id(&id, entity.as_ref());
                let of = Of {
                    detector: &detector,
                    id: Some(&id),
                    entity: entity.as_ref(),
                    model: Some(&model_id),
                    task: None,
                };
                // Intervals without documents are no news in the past.
                judge(&of, &mut known.model, before, false, &mut results);
                judge(&of, &mut known.model, rows, entity.is_none(), &mut results);
                known.model.rest();
                known.used = now();
                if known.used - known.kept > KEPT_EVERY {
                    kept.extend(known.keep(&id, entity.as_ref(), since));
                }
            }
            Ok((work, results, kept))
        });
        let (work, results, kept) = done
            .await
            .map_err(|err| Failed::without_answer(err.reason()))?;
        for (entity, known, ..) in work {
            watch.models.insert(entity, known);
        }
        self.access.write(self.detector, results).await?;
        self.access.keep(kept).await
    }

    /// Takes models of entities out of memory that had no document for a while before `end`.
    async fn drop_idle(&self, watch: &mut Watch, end: i64) -> Result<(), Failed> {
        let idle = (IDLE.0 * self.detector.interval.millis()).max(IDLE.1);
        let gone = watch
            .models
            .extract_if(|_, known| end - known.model.until > idle);
        let gone: Vec<_> = gone.collect();
        self.keep_all(gone).await
    }

    /// Keeps the models `gone` in the index, which are in memory no more.
    async fn keep_all(&self, gone: Vec<(Option<Entity>, Known)>) -> Result<(), Failed> {
        for (entity, mut known) in gone {
            let kept = known.keep(self.id, entity.as_ref(), self.since);
            self.access.keep(kept.into_iter().collect()).await?;
        }
        Ok(())
    }

    /// Ends the `watch`, and keeps what it knows.
    pub async fn end(&self, watch: &mut Watch) -> Result<(), Failed> {
        watch.covered = 0;
        let models = std::mem::take(&mut watch.models);
        self.keep_all(models.into_iter().collect()).await
    }
}

impl Known {
    /// The document that keeps the model of `entity`, with its id.
    fn keep(&mut self, id: &str, entity: Option<&Entity>, since: i64) -> Option<(String, Value)> {
        let model_id = model_id(id, entity);
        self.kept = now();
        match self.model.write() {
            Ok(model) => {
                let mut document = json!({
                    "detector_id": id, "since": since, "last_update_time": self.kept, "model": model
                });
                if let Some(entity) = entity {
                    document["entity"] = entity.render();
                }
                Some((model_id, document))
            }
            Err(reason) => {
                tracing::warn!("the model [{model_id}] cannot be kept: {reason}");
                None
            }
        }
    }
}

impl Watch {
    /// The models: their entities, until when they looked, when they were used and kept, and how many rows they need.
    pub(super) fn models(&self) -> impl Iterator<Item = Shown<'_>> {
        self.models.iter().map(|(entity, known)| Shown {
            entity: entity.as_ref(),
            until: known.model.until,
            used: known.used,
            kept: known.kept,
            needs: known.model.needs(),
        })
    }

    pub(super) fn len(&self) -> usize {
        self.models.len()
    }
}

/// What the profile shows of a model.
pub(super) struct Shown<'a> {
    pub entity: Option<&'a Entity>,
    pub until: i64,
    pub used: i64,
    pub kept: i64,
    pub needs: u64,
}

/// Gives `model` the `rows` and puts the results to `results`. With `with_missing`, rows without documents have one too.
pub(super) fn judge(
    of: &Of,
    model: &mut Model,
    rows: &[Row],
    with_missing: bool,
    results: &mut Results,
) {
    // Looking at the same rows again writes the same documents.
    let whose: Vec<&str> = of.task.into_iter().chain(of.model).collect();
    let whose = whose.join(":");
    for row in rows {
        let judged = model.take(of.detector, row);
        let at = now();
        let result = match &judged {
            Some(judged) => of.result(row, judged, at),
            None if with_missing => of.error(row, NO_DATA, at),
            _ => continue,
        };
        results.push((format!("{whose}:{}", row.end), result));
    }
}

/// The rows of `entity` from `start` to before `end`, in as many searches as it takes.
pub(super) async fn rows(
    access: &Access,
    detector: &Definition,
    entity: Option<&Entity>,
    (start, end): (i64, i64),
) -> Result<Vec<Row>, Failed> {
    let piece = search::MOST_ROWS * detector.interval.millis();
    let mut rows = Vec::new();
    let mut at = start;
    while at < end {
        let to = end.min(at + piece);
        let answer = access
            .search(detector, &search::rows(detector, entity, (at, to)))
            .await?;
        rows.extend(row::rows(detector, &answer, (at, to)));
        at = to;
    }
    Ok(rows)
}
