//! What learns the rows of a stream: for a detector or for a forecaster.

use serde_json::Value;

use crate::{
    definition::{Definition, Purpose},
    forecast::Foreseer,
    model::Model,
    result::Of,
    row::Row,
};

#[derive(Debug, Clone)]
pub enum Learner {
    Model(Box<Model>),
    Foreseer(Box<Foreseer>),
}

impl Learner {
    /// One that knows nothing, whose [`model_id`](crate::model::model_id) is `id`.
    #[must_use]
    pub fn new(detector: &Definition, id: &str) -> Self {
        match detector.purpose {
            Purpose::Detect => Self::Model(Box::new(Model::new(detector, id))),
            Purpose::Forecast => Self::Foreseer(Box::new(Foreseer::new(detector, id))),
        }
    }

    /// The end of the last row, whether there was something in it or not; 0 before the first.
    #[must_use]
    pub const fn until(&self) -> i64 {
        match self {
            Self::Model(model) => model.until,
            Self::Foreseer(foreseer) => foreseer.until,
        }
    }

    /// How many rows it still needs before it says something of the next.
    #[must_use]
    pub fn needs(&self) -> u64 {
        match self {
            Self::Model(model) => model.needs(),
            Self::Foreseer(foreseer) => foreseer.needs(),
        }
    }

    /// Follows the rules of `detector`, which may have changed.
    pub fn follow(&mut self, detector: &Definition) {
        if let Self::Model(model) = self {
            model.follow(detector);
        }
    }

    /// Takes less memory until the next row.
    pub fn rest(&mut self) {
        match self {
            Self::Model(model) => model.rest(),
            Self::Foreseer(foreseer) => foreseer.rest(),
        }
    }

    /// It as a text, to keep it.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub fn write(&self) -> Result<String, String> {
        match self {
            Self::Model(model) => model.write(),
            Self::Foreseer(foreseer) => foreseer.write(),
        }
    }

    /// The one for this `purpose` that [`Learner::write`] wrote.
    ///
    /// # Errors
    ///
    /// It is something else.
    pub fn read(purpose: Purpose, text: &str) -> Result<Self, String> {
        Ok(match purpose {
            Purpose::Detect => Self::Model(Box::new(Model::read(text)?)),
            Purpose::Forecast => Self::Foreseer(Box::new(Foreseer::read(text)?)),
        })
    }

    /// Takes the next `row`, and gives the documents about it at `now`. None when nothing can be said of it: too much is
    /// missing.
    pub fn take(&mut self, of: &Of, row: &Row, now: i64) -> Vec<Value> {
        match self {
            Self::Model(model) => {
                let judged = model.take(of.detector, row);
                judged
                    .map(|judged| of.result(row, &judged, now))
                    .into_iter()
                    .collect()
            }
            Self::Foreseer(foreseer) => {
                let ahead = foreseer.take(of.detector, row);
                ahead
                    .map(|ahead| of.forecasts(row, &ahead, now))
                    .unwrap_or_default()
            }
        }
    }
}
