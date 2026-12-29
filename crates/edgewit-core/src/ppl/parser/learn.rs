//! The commands that learn from the rows (ADR 0484): `kmeans`, `ad` and `ml`.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/ml/>

use edgewit_learn::algorithm::{Algorithm, Parameters};
use serde_json::{Map, Value};

use super::{Command, Parser, invalid};
use crate::{
    ppl::{
        command::{Action, Learn},
        failed,
    },
    sql::{SqlError, lexer::Token},
};

/// What an argument is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Whole,
    Number,
}

const KMEANS: &[(&str, Kind)] = &[
    ("centroids", Kind::Whole),
    ("iterations", Kind::Whole),
    ("distance_type", Kind::Text),
];

const FORESTS: &[(&str, Kind)] = &[
    ("number_of_trees", Kind::Whole),
    ("shingle_size", Kind::Whole),
    ("sample_size", Kind::Whole),
    ("output_after", Kind::Whole),
    ("time_decay", Kind::Number),
    ("anomaly_rate", Kind::Number),
    ("category_field", Kind::Text),
    ("time_field", Kind::Text),
    ("date_format", Kind::Text),
    ("time_zone", Kind::Text),
    ("training_data_size", Kind::Whole),
    ("anomaly_score_threshold", Kind::Number),
];

/// The names that OpenSearch's `ml` reads, where they are not those that its documentation has.
const OTHER_NAMES: &[(&str, &str)] = &[
    ("centroid", "centroids"),
    ("iteration", "iterations"),
    ("distType", "distance_type"),
    ("numberTrees", "number_of_trees"),
    ("shingleSize", "shingle_size"),
    ("sampleSize", "sample_size"),
    ("outputAfter", "output_after"),
    ("timeDecay", "time_decay"),
    ("anomalyRate", "anomaly_rate"),
    ("timeField", "time_field"),
    ("dateFormat", "date_format"),
    ("timeZone", "time_zone"),
    ("trainingDataSize", "training_data_size"),
    ("anomalyScoreThreshold", "anomaly_score_threshold"),
    ("model_id", "modelid"),
];

/// Takes the text `name` out of `given`.
fn text(given: &mut Map<String, Value>, name: &str) -> Result<Option<String>, SqlError> {
    match given.remove(name) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(other) => Err(invalid(format!(
            "The argument [{name}] is a text, not [{other}]"
        ))),
    }
}

/// Puts the argument `name` with its `value` into `given`, which has none of that name.
fn put(given: &mut Map<String, Value>, name: String, value: Value) -> Result<(), SqlError> {
    if let Some(before) = given.get(&name) {
        let shown = |value: &Value| {
            value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned)
        };
        return Err(invalid(format!(
            "Multiple entries with same key: {name}={} and {name}={}",
            shown(&value),
            shown(before)
        )));
    }
    given.insert(name, value);
    Ok(())
}

/// The command that lets `algorithm` do `action` with the arguments in `given`.
fn learn(
    action: Action,
    algorithm: Algorithm,
    mut given: Map<String, Value>,
) -> Result<Command, SqlError> {
    // Its name counts, in capitals or not.
    if let Some(Value::String(distance)) = given.get_mut("distance_type") {
        *distance = distance.to_uppercase();
    }
    let category = text(&mut given, "category_field")?;
    if category.is_some() && matches!(action, Action::Train { .. }) {
        return Err(invalid(
            "The argument [category_field] would need a model for each category: train one after the other",
        ));
    }
    let shown = Value::Object(given.clone());
    Ok(Command::Learn(Box::new(Learn {
        action,
        algorithm,
        parameters: Parameters::read(algorithm, Some(&shown)).map_err(failed)?,
        given,
        category,
    })))
}

/// The forest for the arguments in `given`: rows with times follow each other.
fn forest(given: &Map<String, Value>) -> Algorithm {
    if given.contains_key("time_field") {
        Algorithm::FitRcf
    } else {
        Algorithm::BatchRcf
    }
}

impl Parser {
    /// The command `word`, whose name was read; `None` for one that is not here.
    pub(super) fn on_learning(&mut self, word: &str) -> Option<Result<Command, SqlError>> {
        Some(match word {
            "kmeans" => self
                .arguments(KMEANS)
                .and_then(|given| learn(Action::Both, Algorithm::Kmeans, given)),
            "ad" => self
                .arguments(FORESTS)
                .and_then(|given| learn(Action::Both, forest(&given), given)),
            "ml" => self.ml(),
            _ => return None,
        })
    }

    /// The arguments up to the end of the command, all of them in `known`.
    fn arguments(&mut self, known: &[(&str, Kind)]) -> Result<Map<String, Value>, SqlError> {
        let mut given = Map::new();
        while !self.is_done() {
            let name = match self.tokens.get(self.at) {
                Some((Token::Name(name), _)) => name.to_ascii_lowercase(),
                _ => return Err(self.unexpected()),
            };
            let kind = known.iter().find(|(known, _)| *known == name);
            let kind = kind.ok_or_else(|| self.unexpected())?.1;
            self.at += 1;
            self.symbol("=")?;
            let at = self.at;
            let value = self.argument()?;
            let fits = match kind {
                Kind::Text => value.is_string(),
                Kind::Whole => value.is_i64(),
                Kind::Number => value.is_number(),
            };
            if !fits {
                self.at = at;
                return Err(self.unexpected());
            }
            put(&mut given, name, value)?;
        }
        Ok(given)
    }

    fn argument(&mut self) -> Result<Value, SqlError> {
        self.take_symbol("+");
        let value = match self.tokens.get(self.at) {
            Some((Token::Text(text), _)) => Value::from(text.clone()),
            Some((Token::Number(text), _)) => {
                serde_json::from_str(text).map_err(|_| self.unexpected())?
            }
            Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("true") => true.into(),
            Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("false") => false.into(),
            _ => return Err(self.unexpected()),
        };
        self.at += 1;
        Ok(value)
    }

    /// `ml action='train' algorithm='kmeans' centroids=2`.
    fn ml(&mut self) -> Result<Command, SqlError> {
        let mut given = Map::new();
        while !self.is_done() {
            let name = self.name()?;
            self.symbol("=")?;
            let value = self.argument()?;
            let other = OTHER_NAMES.iter().find(|(other, _)| *other == name);
            let name = other.map_or(name, |(_, known)| (*known).to_owned());
            put(&mut given, name, value)?;
        }
        let action = text(&mut given, "action")?;
        let algorithm = text(&mut given, "algorithm")?;
        let algorithm = algorithm.ok_or_else(|| invalid("The parameter algorithm is required."))?;
        let (algorithm, known) = match algorithm.to_ascii_lowercase().as_str() {
            "kmeans" => (Algorithm::Kmeans, KMEANS),
            "rcf" => (forest(&given), FORESTS),
            _ => return Err(invalid(format!("unsupported algorithm: {algorithm}."))),
        };
        let action = match action.as_deref() {
            Some("trainandpredict") => Action::Both,
            Some("train") => Action::Train {
                is_later: match given.remove("async") {
                    None => false,
                    Some(Value::Bool(is_later)) => is_later,
                    Some(_) => {
                        return Err(invalid("The argument [async] is either true or false"));
                    }
                },
            },
            Some("predict") => Action::Predict(
                text(&mut given, "modelid")?
                    .ok_or_else(|| invalid("The model ID is required for prediction."))?,
            ),
            _ => {
                return Err(invalid(
                    "Action error. Please indicate train, predict or trainandpredict.",
                ));
            }
        };
        let is_known = |name: &String| {
            name == "category_field" || known.iter().any(|(known, _)| known == name)
        };
        if let Some(name) = given.keys().find(|name| !is_known(name)) {
            let names: Vec<&str> = known.iter().map(|(name, _)| *name).collect();
            return Err(invalid(format!(
                "The argument [{name}] is not one of this ml command, which takes [{}]",
                names.join(", ")
            )));
        }
        learn(action, algorithm, given)
    }
}

#[cfg(test)]
mod tests;
