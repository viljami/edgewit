//! The parameters of the two regressions: the same names, with other defaults.

use serde_json::{Map, Value};

use crate::{
    Fault,
    frame::Frame,
    linear::{Decay, Rule, Search},
    parameters::{double, long, read, text, whole},
};

/// What is to become small.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Objective {
    Squared,
    Absolute,
    /// Squared up to a distance of 5, absolute beyond.
    Huber,
    /// Shares of the labels that are as likely as they can be.
    Likelihood,
    /// The right label has to win by 1.
    Hinge,
}

/// The parameters of a request.
#[derive(Debug, Clone, PartialEq)]
pub struct Given {
    pub objective: Objective,
    pub search: Search,
    target: Option<String>,
    /// Why they cannot be used, which OpenSearch says when the work begins.
    fault: Option<&'static str>,
}

/// One of `known`, whose names are those of the Java class `kind`.
fn choice<T: Copy>(
    fields: Option<&Map<String, Value>>,
    name: &str,
    (kind, known): (&str, &[(&str, T)]),
) -> Result<Option<T>, Fault> {
    let Some(given) = text(fields, name) else {
        return Ok(None);
    };
    let given = given.to_uppercase();
    let found = known.iter().find(|(name, _)| *name == given);
    let found = found.map(|(_, value)| *value).ok_or_else(|| {
        let package = "org.opensearch.ml.common.input.parameter.regression";
        Fault::argument(format!("No enum constant {package}.{kind}.{given}"))
    })?;
    Ok(Some(found))
}

#[derive(Clone, Copy)]
enum Kind {
    Steps(Decay),
    AdaGrad,
    AdaDelta,
    Adam,
    RmsProp,
}

const KINDS: &[(&str, Kind)] = &[
    ("SIMPLE_SGD", Kind::Steps(Decay::None)),
    ("LINEAR_DECAY_SGD", Kind::Steps(Decay::Linear)),
    ("SQRT_DECAY_SGD", Kind::Steps(Decay::Root)),
    ("ADA_GRAD", Kind::AdaGrad),
    ("ADA_DELTA", Kind::AdaDelta),
    ("ADAM", Kind::Adam),
    ("RMS_PROP", Kind::RmsProp),
];

const LINEAR: &[(&str, Objective)] = &[
    ("ABSOLUTE_LOSS", Objective::Absolute),
    ("HUBER", Objective::Huber),
    ("SQUARED_LOSS", Objective::Squared),
];
const LOGISTIC: &[(&str, Objective)] = &[
    ("HINGE", Objective::Hinge),
    ("LOGMULTICLASS", Objective::Likelihood),
];

/// The most epochs a regression may run. OpenSearch sets no upper bound, so a tiny `_train` request
/// could pin a processor core for as long as it liked; Edgewit caps it at 100× the linear default, to
/// keep an ordinary write user from taking a node down. A deliberate, documented difference from
/// OpenSearch (see the compatibility page).
const EPOCHS_MAX: i32 = 100_000;

/// What a regression does when it is not told.
struct Defaults {
    /// The Java class of its parameters.
    class: &'static str,
    objectives: &'static [(&'static str, Objective)],
    objective: Objective,
    rate: f64,
    epsilon: f64,
    epochs: i32,
    /// Whether the numbers that only some rules use have limits too.
    is_strict: bool,
}

/// The numbers that were given.
struct Numbers {
    rate: Option<f64>,
    momentum: Option<f64>,
    epsilon: Option<f64>,
    first: Option<f64>,
    second: Option<f64>,
    decay: Option<f64>,
    epochs: Option<i32>,
    batch: Option<i32>,
    logging: Option<i32>,
}

impl Numbers {
    fn read(fields: Option<&Map<String, Value>>) -> Result<Self, Fault> {
        Ok(Self {
            rate: double(fields, "learning_rate")?,
            momentum: double(fields, "momentum_factor")?,
            epsilon: double(fields, "epsilon")?,
            first: double(fields, "beta1")?,
            second: double(fields, "beta2")?,
            decay: double(fields, "decay_rate")?,
            epochs: whole(fields, "epochs")?,
            batch: whole(fields, "batch_size")?,
            logging: whole(fields, "logging_interval")?,
        })
    }

    /// What cannot be used. Only a strict algorithm looks at the numbers that some rules alone use.
    fn fault(&self, is_strict: bool) -> Option<&'static str> {
        let is_less = |number: Option<f64>| number.is_some_and(|number| number < 0.0);
        let is_closed = |number: Option<f64>| number.is_some_and(|n| n <= 0.0 || n >= 1.0);
        let is_under = |number: Option<i32>, least| number.is_some_and(|n| n < least);
        let is_over = |number: Option<i32>, most| number.is_some_and(|n| n > most);
        let of_rules = [
            (
                is_less(self.momentum),
                "MomentumFactor should not be negative.",
            ),
            (
                is_closed(self.first),
                "Beta1 should be in an open interval (0,1).",
            ),
            (
                is_closed(self.second),
                "Beta2 should be in an open interval (0,1).",
            ),
            (is_less(self.decay), "DecayRate should not be negative."),
        ];
        let of_all = [
            (is_less(self.rate), "Learning rate should not be negative."),
            (is_less(self.epsilon), "Epsilon should not be negative."),
            (is_under(self.epochs, 0), "Epochs should not be negative."),
            (
                is_over(self.epochs, EPOCHS_MAX),
                "Epochs should not be over 100000.",
            ),
            (
                is_under(self.batch, 0),
                "MiniBatchSize should not be negative.",
            ),
            (is_under(self.batch, 1), "MiniBatchSize should not be 0."),
            (is_under(self.logging, -1), "Invalid Logging intervals"),
        ];
        let of_rules = of_rules.into_iter().filter(|_| is_strict);
        let mut faults = of_rules.chain(of_all);
        faults.find_map(|(is_wrong, why)| is_wrong.then_some(why))
    }

    fn rule(&self, kind: Kind, ahead: bool, defaults: &Defaults) -> Rule {
        let rate = self.rate.unwrap_or(defaults.rate);
        let epsilon = self.epsilon.unwrap_or(defaults.epsilon);
        let momentum = self.momentum.unwrap_or(0.0);
        match kind {
            Kind::Steps(decay) => Rule::Steps {
                rate,
                momentum,
                ahead,
                decay,
            },
            Kind::AdaGrad => Rule::AdaGrad { rate, epsilon },
            Kind::AdaDelta => Rule::AdaDelta {
                rho: momentum,
                epsilon,
            },
            Kind::Adam => Rule::Adam {
                rate,
                first: self.first.unwrap_or(0.9),
                second: self.second.unwrap_or(0.99),
                epsilon,
            },
            Kind::RmsProp => Rule::RmsProp {
                rate,
                rho: momentum,
                epsilon,
                decay: self.decay.unwrap_or(0.9),
            },
        }
    }
}

impl Given {
    pub(crate) fn linear(given: Option<&Value>) -> Result<Self, Fault> {
        let defaults = Defaults {
            class: "LinearRegressionParams",
            objectives: LINEAR,
            objective: Objective::Squared,
            rate: 0.01,
            epsilon: 1e-6,
            epochs: 1000,
            is_strict: true,
        };
        Self::read(given, &defaults)
    }

    pub(crate) fn logistic(given: Option<&Value>) -> Result<Self, Fault> {
        let defaults = Defaults {
            class: "LogisticRegressionParams",
            objectives: LOGISTIC,
            objective: Objective::Likelihood,
            rate: 1.0,
            epsilon: 0.1,
            epochs: 5,
            is_strict: false,
        };
        Self::read(given, &defaults)
    }

    fn read(given: Option<&Value>, defaults: &Defaults) -> Result<Self, Fault> {
        let fields = read(given)?;
        let class = |name: &str| format!("{}.{name}", defaults.class);
        let objectives = (&*class("ObjectiveType"), defaults.objectives);
        let objective = choice(fields, "objective", objectives)?;
        let kind = choice(fields, "optimiser", (&class("OptimizerType"), KINDS))?;
        let momenta: &[(&str, bool)] = &[("STANDARD", false), ("NESTEROV", true)];
        let ahead = choice(fields, "momentum_type", (&class("MomentumType"), momenta))?;
        let numbers = Numbers::read(fields)?;
        let kind = kind.unwrap_or(Kind::AdaGrad);
        let batch = numbers.batch.and_then(|batch| batch.try_into().ok());
        Ok(Self {
            objective: objective.unwrap_or(defaults.objective),
            search: Search {
                rule: numbers.rule(kind, ahead.unwrap_or(false), defaults),
                epochs: numbers.epochs.unwrap_or(defaults.epochs),
                batch: batch.unwrap_or(1),
                seed: long(fields, "seed")?.unwrap_or(12_345).cast_unsigned(),
            },
            target: text(fields, "target"),
            fault: numbers.fault(defaults.is_strict),
        })
    }

    /// Checks what OpenSearch checks when the work begins.
    pub(crate) fn check(&self, algorithm: &str) -> Result<(), Fault> {
        self.fault
            .map_or(Ok(()), |why| Err(Fault::parameter(algorithm, why)))
    }

    /// The column that the others are to explain, and where it is in `frame`.
    pub(super) fn target<'a>(&'a self, frame: &Frame) -> Result<(&'a str, usize), Fault> {
        let target = self.target.as_deref().filter(|target| !target.is_empty());
        let target = target.ok_or_else(|| {
            Fault::argument("Empty target when generating dataset from data frame.")
        })?;
        let at = frame.columns.iter().position(|(name, _)| name == target);
        let at = at.ok_or_else(|| {
            Fault::argument("No matched target when generating dataset from data frame.")
        })?;
        Ok((target, at))
    }
}
