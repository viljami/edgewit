//! One similarity from its settings, as OpenSearch's `SimilarityProviders` reads them.

use std::{collections::BTreeMap, sync::Arc};

use serde_json::Value;

use super::{
    Formula, Scripted, Similarity,
    formulas::{Dfr, Distribution, Effect, Ib, Independence, Lambda, Model, Normalization},
};
use crate::{
    analysis::params,
    error::IndexError,
    java_number,
    painless::{self, Definition},
    search::describe::java_float,
};

const TYPE: &str = "type";
const OVERLAPS: &str = "discount_overlaps";
const NORMALIZATION: [&str; 5] = [
    "normalization",
    "normalization.h1.c",
    "normalization.h2.c",
    "normalization.h3.c",
    "normalization.z.z",
];

/// The similarity `name` that `settings` define.
///
/// # Errors
///
/// OpenSearch's for settings that it refuses, and Edgewit's `illegal_argument_exception` for a stored script.
pub(super) fn define(name: &str, settings: BTreeMap<&str, &str>) -> Result<Similarity, IndexError> {
    let Some(&kind) = settings.get(TYPE) else {
        return Err(IndexError::illegal_argument(format!(
            "Similarity [{name}] must have an associated type"
        )));
    };
    let given = Given { kind, settings };
    let (formula, counts_overlaps) = match kind {
        "BM25" | "LegacyBM25" => {
            given.only(&["k1", "b", OVERLAPS])?;
            given.bm25()?
        }
        "boolean" => {
            given.only(&[])?;
            (Formula::Boost, false)
        }
        "DFR" => {
            given.only(&[&["basic_model", "after_effect"], &NORMALIZATION[..]].concat())?;
            let dfr = Dfr {
                model: given.one_of("basic_model", "BasicModel", &MODELS)?,
                effect: given.one_of("after_effect", "AfterEffect", &EFFECTS)?,
                normalization: given.normalization()?,
            };
            (Formula::Dfr(dfr), false)
        }
        "IB" => {
            given.only(&[&["distribution", "lambda"], &NORMALIZATION[..]].concat())?;
            let ib = Ib {
                distribution: match given.get("distribution") {
                    Some("ll") => Distribution::LogLogistic,
                    Some("spl") => Distribution::PowerLaw,
                    other => return Err(unsupported("Distribution", other, "")),
                },
                lambda: match given.get("lambda") {
                    Some("df") => Lambda::Documents,
                    Some("ttf") => Lambda::Occurrences,
                    other => return Err(unsupported("Lambda", other, "")),
                },
                normalization: given.normalization()?,
            };
            (Formula::Ib(ib), false)
        }
        "DFI" => {
            given.only(&["independence_measure"])?;
            let measure = given.one_of("independence_measure", "IndependenceMeasure", &MEASURES)?;
            (Formula::Dfi(measure), false)
        }
        "LMDirichlet" => {
            given.only(&["mu"])?;
            let mu = given.not_negative("mu", "mu", 2000.0)?;
            (Formula::Dirichlet { mu }, false)
        }
        "LMJelinekMercer" => {
            given.only(&["lambda"])?;
            let lambda = given.float("lambda", 0.1)?;
            if !(lambda > 0.0 && lambda <= 1.0) {
                return Err(IndexError::illegal_argument(
                    "lambda must be in the range (0 .. 1]",
                ));
            }
            (Formula::JelinekMercer { lambda }, false)
        }
        "classic" => {
            return Err(IndexError::illegal_argument(
                "The [classic] similarity may not be used anymore. Please use the [BM25] similarity or build a custom \
                 [scripted] similarity instead.",
            ));
        }
        "scripted" => given.scripted(name)?,
        _ => {
            return Err(IndexError::illegal_argument(format!(
                "Unknown Similarity type [{kind}] for [{name}]"
            )));
        }
    };
    Ok(Similarity {
        formula,
        counts_overlaps,
    })
}

/// In the order in which OpenSearch lists them.
const MODELS: [(&str, Model); 4] = [
    ("ine", Model::ExpectedDocuments),
    ("in", Model::Documents),
    ("g", Model::Geometric),
    ("if", Model::Occurrences),
];
const EFFECTS: [(&str, Effect); 2] = [("b", Effect::Bernoulli), ("l", Effect::Laplace)];
const MEASURES: [(&str, Independence); 3] = [
    ("standardized", Independence::Standardized),
    ("saturated", Independence::Saturated),
    ("chisquared", Independence::ChiSquared),
];

/// Names that OpenSearch had once, with what it says of them.
const GONE: [(&str, &str); 4] = [
    (
        "be",
        "Basic model [be] isn't supported anymore, please use another model.",
    ),
    (
        "d",
        "Basic model [d] isn't supported anymore, please use another model.",
    ),
    (
        "p",
        "Basic model [p] isn't supported anymore, please use another model.",
    ),
    (
        "no",
        "After effect [no] isn't supported anymore, please use another effect.",
    ),
];

fn unsupported(what: &str, given: Option<&str>, expected: &str) -> IndexError {
    let given = given.unwrap_or("null");
    IndexError::illegal_argument(format!("Unsupported {what} [{given}]{expected}"))
}

struct Given<'a> {
    kind: &'a str,
    settings: BTreeMap<&'a str, &'a str>,
}

impl Given<'_> {
    fn get(&self, setting: &str) -> Option<&str> {
        self.settings.get(setting).copied()
    }

    /// Refuses settings other than `known`.
    fn only(&self, known: &[&str]) -> Result<(), IndexError> {
        let names = self.settings.keys();
        let unknown: Vec<&str> = names
            .copied()
            .filter(|name| *name != TYPE && !known.contains(name))
            .collect();
        if unknown.is_empty() {
            return Ok(());
        }
        Err(IndexError::illegal_argument(format!(
            "Unknown settings for similarity of type [{}]: [{}]",
            self.kind,
            unknown.join(", ")
        )))
    }

    fn float(&self, setting: &str, default: f32) -> Result<f32, IndexError> {
        let Some(text) = self.get(setting) else {
            return Ok(default);
        };
        java_number::parse_float(text).ok_or_else(|| {
            IndexError::settings(format!(
                "Failed to parse float setting [{setting}] with value [{text}]"
            ))
            .with_caused_by(java_number::refusal(text))
        })
    }

    /// The number `setting`, which Lucene calls `name`.
    fn not_negative(&self, setting: &str, name: &str, default: f32) -> Result<f32, IndexError> {
        let value = self.float(setting, default)?;
        if value.is_finite() && value >= 0.0 {
            return Ok(value);
        }
        Err(illegal(name, value, "must be a non-negative finite value"))
    }

    fn counts_overlaps(&self) -> Result<bool, IndexError> {
        match self.get(OVERLAPS) {
            None | Some("true") => Ok(false),
            Some("false") => Ok(true),
            Some(other) => Err(IndexError::illegal_argument(format!(
                "Failed to parse value [{other}] as only [true] or [false] are allowed."
            ))),
        }
    }

    fn scripted(&self, name: &str) -> Result<(Formula, bool), IndexError> {
        let of = |name: &str| {
            let settings = self.settings.iter();
            let settings = settings.map(|(key, value)| (*key, Value::from(*value)));
            painless::of_settings(name, settings)
        };
        let counts_overlaps = self.counts_overlaps()?;
        let score = of("script")?;
        let mut keys = self.settings.keys();
        let has_weight = keys.any(|key| key.starts_with("weight_script."));
        let weight = has_weight.then(|| of("weight_script")).transpose()?;
        let mut scripts = std::iter::once(&score).chain(&weight);
        if scripts.any(Definition::is_stored) {
            return Err(params::not_supported(
                &format!("a stored script in the similarity [{name}]"),
                "write the script itself as its [source]",
            ));
        }
        let scripted = Scripted::new(score, weight)?;
        Ok((Formula::Scripted(Arc::new(scripted)), counts_overlaps))
    }

    fn bm25(&self) -> Result<(Formula, bool), IndexError> {
        let (k1, b) = (self.float("k1", 1.2)?, self.float("b", 0.75)?);
        let counts_overlaps = self.counts_overlaps()?;
        self.not_negative("k1", "k1", k1)?;
        if !(0.0..=1.0).contains(&b) {
            return Err(illegal("b", b, "must be between 0 and 1"));
        }
        let formula = if self.kind == "BM25" {
            Formula::Bm25 { k1, b }
        } else {
            Formula::LegacyBm25 { k1, b }
        };
        Ok((formula, counts_overlaps))
    }

    /// The one of `known` that `setting` names, which OpenSearch calls a `what`.
    fn one_of<T: Copy>(
        &self,
        setting: &str,
        what: &str,
        known: &[(&str, T)],
    ) -> Result<T, IndexError> {
        let given = self.get(setting);
        if let Some((_, found)) = known.iter().find(|(name, _)| given == Some(name)) {
            return Ok(*found);
        }
        let gone = GONE.iter().filter(|_| setting != "independence_measure");
        let is_effect = setting == "after_effect";
        let mut gone = gone.filter(|(name, _)| (*name == "no") == is_effect);
        if let Some((_, reason)) = gone.find(|(name, _)| given == Some(name)) {
            return Err(IndexError::illegal_argument(*reason));
        }
        let names: Vec<&str> = known.iter().map(|(name, _)| *name).collect();
        let expected = format!(", expected one of [{}]", names.join(", "));
        Err(unsupported(what, given, &expected))
    }

    fn normalization(&self) -> Result<Normalization, IndexError> {
        Ok(match self.get("normalization") {
            Some("no") => Normalization::None,
            Some("h1") => Normalization::H1(self.not_negative("normalization.h1.c", "c", 1.0)?),
            Some("h2") => Normalization::H2(self.not_negative("normalization.h2.c", "c", 1.0)?),
            Some("h3") => {
                Normalization::H3(self.not_negative("normalization.h3.c", "mu", 800.0)?)
            }
            Some("z") => {
                let z = self.float("normalization.z.z", 0.3)?;
                if !(z > 0.0 && z < 0.5) {
                    return Err(illegal("z", z, "must be in the range (0 .. 0.5)"));
                }
                Normalization::Z(z)
            }
            other => return Err(unsupported("Normalization", other, "")),
        })
    }
}

fn illegal(name: &str, value: f32, must: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "illegal {name} value: {}, {must}",
        java_float(value)
    ))
}
