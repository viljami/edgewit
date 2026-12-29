//! The algorithms by name, and what they make.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Fault,
    anomalies::{Batch, BatchGiven, Fit, FitGiven},
    frame::Frame,
    kmeans,
    regression::{Given, Linear, Logistic},
    summary::{self, Summary},
    times::Times,
};

/// Whether the work is still wanted; asked now and then.
pub type Wanted<'a> = &'a dyn Fn() -> bool;

/// An algorithm that learns from rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Kmeans,
    LinearRegression,
    LogisticRegression,
    BatchRcf,
    FitRcf,
    RcfSummarize,
}

impl Algorithm {
    pub const ALL: [Self; 6] = [
        Self::Kmeans,
        Self::LinearRegression,
        Self::LogisticRegression,
        Self::BatchRcf,
        Self::FitRcf,
        Self::RcfSummarize,
    ];

    /// The algorithm `name`, in capitals or not.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        let is_it = |algorithm: &Self| algorithm.name().eq_ignore_ascii_case(name);
        Self::ALL.into_iter().find(is_it)
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Kmeans => "KMEANS",
            Self::LinearRegression => "LINEAR_REGRESSION",
            Self::LogisticRegression => "LOGISTIC_REGRESSION",
            Self::BatchRcf => "BATCH_RCF",
            Self::FitRcf => "FIT_RCF",
            Self::RcfSummarize => "RCF_SUMMARIZE",
        }
    }

    /// Checks that it can say something about the rows that it learns from. One that learns to foretell a column cannot: it
    /// is told that column.
    ///
    /// # Errors
    ///
    /// It is a regression.
    pub fn check_both(self) -> Result<(), Fault> {
        match self {
            Self::Kmeans | Self::BatchRcf | Self::FitRcf | Self::RcfSummarize => Ok(()),
            Self::LinearRegression | Self::LogisticRegression => Err(Fault::argument(format!(
                "{} cannot train and predict at once: train a model, then ask it",
                self.name()
            ))),
        }
    }
}

/// What an algorithm is told besides the rows.
#[derive(Debug, Clone, PartialEq)]
pub enum Parameters {
    Kmeans(kmeans::Parameters),
    Linear(Given),
    Logistic(Given),
    Batch(BatchGiven),
    Fit(FitGiven),
    Summary(summary::Given),
}

impl Parameters {
    /// The `parameters` of a request for `algorithm`.
    ///
    /// # Errors
    ///
    /// One of them has the wrong type.
    pub fn read(algorithm: Algorithm, given: Option<&Value>) -> Result<Self, Fault> {
        Ok(match algorithm {
            Algorithm::Kmeans => Self::Kmeans(kmeans::Parameters::read(given)?),
            Algorithm::LinearRegression => Self::Linear(Given::linear(given)?),
            Algorithm::LogisticRegression => Self::Logistic(Given::logistic(given)?),
            Algorithm::BatchRcf => Self::Batch(BatchGiven::read(given)?),
            Algorithm::FitRcf => Self::Fit(FitGiven::read(given)?),
            Algorithm::RcfSummarize => Self::Summary(summary::Given::read(given)?),
        })
    }

    const fn algorithm(&self) -> Algorithm {
        match self {
            Self::Kmeans(_) => Algorithm::Kmeans,
            Self::Linear(_) => Algorithm::LinearRegression,
            Self::Logistic(_) => Algorithm::LogisticRegression,
            Self::Batch(_) => Algorithm::BatchRcf,
            Self::Fit(_) => Algorithm::FitRcf,
            Self::Summary(_) => Algorithm::RcfSummarize,
        }
    }

    /// Checks what OpenSearch checks when the work begins, not when it reads the request.
    ///
    /// # Errors
    ///
    /// A number is too small or too large.
    pub fn check(&self) -> Result<(), Fault> {
        match self {
            Self::Kmeans(parameters) => parameters.check(),
            Self::Linear(given) | Self::Logistic(given) => given.check(self.algorithm().name()),
            Self::Summary(given) => given.check(),
            Self::Batch(_) | Self::Fit(_) => Ok(()),
        }
    }

    /// How the rows say when they were, for an algorithm that asks for it.
    #[must_use]
    pub const fn times(&self) -> Option<&Times> {
        match self {
            Self::Fit(given) => Some(given.times()),
            _ => None,
        }
    }

    /// The model that `frame` teaches.
    ///
    /// # Errors
    ///
    /// A parameter or a value cannot be used, or nothing sensible was learned.
    pub fn train(&self, frame: &Frame, wanted: Wanted) -> Result<Trained, Fault> {
        self.check()?;
        Ok(match self {
            Self::Kmeans(parameters) => {
                let model = kmeans::Model::train(&frame.numbers()?, parameters, wanted);
                Trained::Kmeans(model.checked()?)
            }
            Self::Linear(given) => Trained::Linear(Linear::train(frame, given, wanted)?),
            Self::Logistic(given) => Trained::Logistic(Logistic::train(frame, given, wanted)?),
            Self::Batch(given) => Trained::Batch(Batch::learn(&frame.numbers()?, given, wanted)?.0),
            Self::Fit(given) => Trained::Fit(Fit::learn(frame, given, wanted)?.0),
            Self::Summary(given) => {
                Trained::Summary(Summary::train(&frame.numbers()?, given, wanted)?)
            }
        })
    }

    /// What the rows of `frame` teach about themselves.
    ///
    /// # Errors
    ///
    /// As [`Parameters::train`] and [`Trained::predict`].
    pub fn train_and_predict(&self, frame: &Frame, wanted: Wanted) -> Result<Frame, Fault> {
        match self {
            Self::Batch(given) => Ok(Batch::learn(&frame.numbers()?, given, wanted)?.1),
            Self::Fit(given) => Ok(Fit::learn(frame, given, wanted)?.1),
            _ => self.train(frame, wanted)?.predict(frame, self),
        }
    }
}

/// What was learned.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Trained {
    #[serde(rename = "KMEANS")]
    Kmeans(kmeans::Model),
    #[serde(rename = "LINEAR_REGRESSION")]
    Linear(Linear),
    #[serde(rename = "LOGISTIC_REGRESSION")]
    Logistic(Logistic),
    #[serde(rename = "BATCH_RCF")]
    Batch(Batch),
    #[serde(rename = "FIT_RCF")]
    Fit(Fit),
    #[serde(rename = "RCF_SUMMARIZE")]
    Summary(Summary),
}

impl Trained {
    #[must_use]
    pub const fn algorithm(&self) -> Algorithm {
        match self {
            Self::Kmeans(_) => Algorithm::Kmeans,
            Self::Linear(_) => Algorithm::LinearRegression,
            Self::Logistic(_) => Algorithm::LogisticRegression,
            Self::Batch(_) => Algorithm::BatchRcf,
            Self::Fit(_) => Algorithm::FitRcf,
            Self::Summary(_) => Algorithm::RcfSummarize,
        }
    }

    /// What the model says about each row of `frame`. The `parameters` are those of the request that asks.
    ///
    /// # Errors
    ///
    /// The frame has none of the columns that the model knows, or a value is no number.
    pub fn predict(&self, frame: &Frame, parameters: &Parameters) -> Result<Frame, Fault> {
        if let (Self::Fit(model), Parameters::Fit(given)) = (self, parameters) {
            return model.predict(frame, given);
        }
        let table = frame.numbers()?;
        match (self, parameters) {
            (Self::Kmeans(model), _) => model.predict(&table),
            (Self::Linear(model), _) => model.predict(&table),
            (Self::Logistic(model), _) => model.predict(&table),
            (Self::Summary(model), _) => model.predict(&table),
            (Self::Batch(model), Parameters::Batch(given)) => model.predict(&table, given),
            (Self::Batch(_) | Self::Fit(_), _) => Err(Fault::argument(format!(
                "The model is one of {}",
                self.algorithm().name()
            ))),
        }
    }
}
