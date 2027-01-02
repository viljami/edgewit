//! A forecaster that is tried once: it learns from the documents before now, and says what it expects after each row of
//! them.

use edgewit_core::search::now;
use edgewit_detector::{
    definition::{Definition, FEWEST_ROWS},
    entity::Entity,
    learner::Learner,
    model::model_id,
    result::no_data,
    row, search,
    task::{State, Task},
};

use super::{
    access::Access,
    learning::{Empty, Whose, learn, rows},
    store,
};
use crate::internal::Failed;

pub(super) struct Trial<'a> {
    pub access: &'a Access,
    /// The forecaster.
    pub id: &'a str,
    pub task: &'a Task,
    pub forecaster: Definition,
}

impl Trial<'_> {
    /// Tries it, and stores how that ended. Whether that led to forecasts.
    ///
    /// # Errors
    ///
    /// Why that could not be stored.
    pub async fn go(&self) -> Result<bool, String> {
        let error = self.work().await.map_err(|failed| failed.reason).err();
        let state = match error {
            None => State::TestComplete,
            Some(_) => State::InitTestFailed,
        };
        self.record(move |task| task.end(state, error.clone(), now()))
            .await?;
        Ok(state == State::TestComplete)
    }

    async fn work(&self) -> Result<(), Failed> {
        let forecaster = &self.forecaster;
        let every = forecaster.interval.millis();
        let end = self.task.started - forecaster.delay.millis();
        let newest = (end - every, end);
        let missing = || Failed::without_answer(no_data(forecaster.purpose, self.id, newest));
        let mut made = false;
        if forecaster.is_parted() {
            let mut after = None;
            loop {
                let body = search::entities(forecaster, newest, after.as_ref());
                let answer = self.access.search(forecaster, &body).await?;
                let (found, next) = row::entities(forecaster, &answer, newest);
                for (entity, _) in found {
                    if !self.goes_on().await? {
                        return Ok(());
                    }
                    made |= self.look(Some(&entity), end).await?;
                }
                after = next;
                if after.is_none() {
                    break;
                }
            }
        } else {
            made = self.look(None, end).await?;
        }
        made.then_some(()).ok_or_else(missing)
    }

    /// Whether nobody began another trial.
    async fn goes_on(&self) -> Result<bool, Failed> {
        let going = self.record(|task| task.updated = now()).await;
        going.map_err(Failed::without_answer)
    }

    /// Learns the rows of `entity` before `end`. Whether that led to forecasts.
    async fn look(&self, entity: Option<&Entity>, end: i64) -> Result<bool, Failed> {
        let count = self.forecaster.history.max(FEWEST_ROWS) + 1;
        let span = i64::try_from(count).unwrap_or_default() * self.forecaster.interval.millis();
        let mut rows = rows(
            self.access,
            &self.forecaster,
            entity,
            (end - span, end),
            Empty::Counted,
        )
        .await?;
        let first = rows.iter().position(row::Row::is_whole);
        rows.drain(..first.unwrap_or(rows.len()));
        let whose = Whose {
            id: self.id,
            entity,
            task: Some(&self.task.id),
        };
        let learner = Learner::new(&self.forecaster, &model_id(self.id, entity));
        let (_, has_forecasts) =
            learn(self.access, &self.forecaster, whose, (learner, rows)).await?;
        Ok(has_forecasts)
    }

    async fn record(&self, edit: impl Fn(&mut Task) + Send + 'static) -> Result<bool, String> {
        store::record_from(self.access, self.task.id.clone(), edit).await
    }
}
