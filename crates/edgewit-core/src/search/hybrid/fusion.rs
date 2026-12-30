//! What a search pipeline does with the scores of a `hybrid`: its `normalization-processor` or `score-ranker-processor`.

use serde_json::{Map, Value};

use super::{
    combination::{Combination, Technique},
    normalization::{
        Normalization, RANK_CONSTANT,
        bounds::{Bounds, unrecognized},
    },
    weights,
};
use crate::{
    error::IndexError,
    ingest::{config::Config, java},
    json_tree::Field,
};

/// How the scores are made comparable, and then one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fusion {
    pub normalization: Normalization,
    pub combination: Combination,
    /// Whether the pipeline has a `hybrid_score_explanation`, which tells how the score of a hit came to be.
    pub explains: bool,
}

const WEIGHTS: &str = "weights";

impl Fusion {
    /// Reads the options of a `normalization-processor`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parse_exception` for a value of the wrong type, and its `illegal_argument_exception` for one that it
    /// does not know.
    pub fn normalized(config: &mut Config) -> Result<Self, IndexError> {
        let mut fusion = Self::default();
        if let Some((technique, parameters)) = clause(config, "normalization")? {
            fusion.normalization = normalization(technique.as_deref(), &parameters)?;
        }
        if let Some((technique, parameters)) = clause(config, "combination")? {
            let technique = technique.map(|name| Technique::named(&name).ok_or_else(unsupported));
            fusion.combination = Combination {
                technique: technique.transpose()?.unwrap_or_default(),
                weights: weights_in(&parameters)?,
            };
        }
        fusion.check()?;
        Ok(fusion)
    }

    /// Reads the options of a `score-ranker-processor`.
    ///
    /// # Errors
    ///
    /// Those of [`Fusion::normalized`].
    pub fn ranked(config: &mut Config) -> Result<Self, IndexError> {
        let mut fusion = Self {
            normalization: Normalization::Rrf(RANK_CONSTANT),
            combination: Combination {
                technique: Technique::Rrf,
                ..Combination::default()
            },
            explains: false,
        };
        let Some(mut options) = config.opt_map("combination")? else {
            return Ok(fusion);
        };
        let constant = options.remove("rank_constant");
        let (technique, parameters) = technique(config, options)?;
        if let Some(name) = technique.filter(|name| name != "rrf") {
            return Err(IndexError::illegal_argument(format!(
                "provided combination technique is not supported by [score-ranker-processor], supported technique is \
                 [rrf], got [{name}]"
            )));
        }
        if let Some(constant) = constant {
            fusion.normalization = Normalization::Rrf(rank_constant(&constant)?);
        }
        fusion.combination.weights = weights_in(&parameters)?;
        Ok(fusion)
    }

    /// Checks that the two go together.
    fn check(&self) -> Result<(), IndexError> {
        const MEANS: &str = "geometric_mean, arithmetic_mean, harmonic_mean";
        let technique = self.combination.technique;
        let (fits, known) = match self.normalization {
            Normalization::ZScore => (technique == Technique::ArithmeticMean, "arithmetic_mean"),
            _ => (technique != Technique::Rrf, MEANS),
        };
        if fits {
            return Ok(());
        }
        Err(IndexError::illegal_argument(format!(
            "provided combination technique {} is not supported for normalization technique {}. Supported techniques \
             are: {known}",
            technique.name(),
            self.normalization.name()
        )))
    }
}

/// The error for the `fusion` of a `hybrid`, which no search pipeline gives.
pub(super) fn inline(param: &Field) -> IndexError {
    let why = "[hybrid] query [fusion] is not supported by Edgewit: name the techniques in the \
               normalization-processor or score-ranker-processor of a search pipeline";
    IndexError::parsing(why, param.value.pos)
}

type Options = (Option<String>, Map<String, Value>);

/// The `technique` and `parameters` of the option `name`.
fn clause(config: &mut Config, name: &str) -> Result<Option<Options>, IndexError> {
    let options = config.opt_map(name)?;
    options
        .map(|options| technique(config, options))
        .transpose()
}

/// The `technique` and `parameters` in `options`. As in OpenSearch, anything else there does not count.
fn technique(config: &Config, options: Map<String, Value>) -> Result<Options, IndexError> {
    let mut options = Config::new(config.kind(), config.tag().map(str::to_owned), options);
    let technique = options.opt_string("technique")?;
    let parameters = options.opt_map("parameters")?.unwrap_or_default();
    Ok((technique, parameters))
}

fn normalization(
    technique: Option<&str>,
    parameters: &Map<String, Value>,
) -> Result<Normalization, IndexError> {
    const CONSTANT: &str = "rank_constant";
    let plain = |technique| {
        if parameters.is_empty() {
            Ok(technique)
        } else {
            Err(unrecognized())
        }
    };
    match technique.unwrap_or("min_max") {
        "min_max" => Bounds::parse(parameters).map(Normalization::MinMax),
        "l2" => plain(Normalization::L2),
        "z_score" => plain(Normalization::ZScore),
        "rrf" => {
            if parameters.keys().any(|name| name != CONSTANT) {
                return Err(unrecognized());
            }
            let constant = parameters.get(CONSTANT).map(rank_constant);
            Ok(Normalization::Rrf(
                constant.transpose()?.unwrap_or(RANK_CONSTANT),
            ))
        }
        _ => Err(IndexError::illegal_argument(
            "provided normalization technique is not supported",
        )),
    }
}

/// The error for a combination that OpenSearch does not have.
fn unsupported() -> IndexError {
    IndexError::illegal_argument("provided combination technique is not supported")
}

fn weights_in(parameters: &Map<String, Value>) -> Result<Vec<f32>, IndexError> {
    if parameters.keys().any(|name| name != WEIGHTS) {
        return Err(IndexError::illegal_argument(
            "provided parameter for combination technique is not supported. supported parameters are [weights]",
        ));
    }
    let weights = parameters.get(WEIGHTS).map(weights::of_processor);
    Ok(weights.transpose()?.unwrap_or_default())
}

fn rank_constant(value: &Value) -> Result<u16, IndexError> {
    let text = java::to_string(value);
    let constant: i32 = text.parse().map_err(|_| {
        IndexError::illegal_argument("parameter [rank_constant] must be an integer")
    })?;
    let known = u16::try_from(constant).ok();
    known
        .filter(|constant| (1..=10_000).contains(constant))
        .ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "rank constant must be in the interval between 1 and 10000, submitted rank constant: {constant}"
            ))
        })
}
