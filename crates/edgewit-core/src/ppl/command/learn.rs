//! What `kmeans`, `ad` and `ml` ask for (ADR 0484).

use edgewit_learn::algorithm::{Algorithm, Parameters};
use serde_json::{Map, Value};

use crate::{mapping::FieldType, sql::rows::Column};

/// An algorithm that learns from the rows, or that knows something about them.
#[derive(Debug, Clone, PartialEq)]
pub struct Learn {
    pub action: Action,
    pub algorithm: Algorithm,
    /// The parameters as the API of the algorithms has them, and as they were read.
    pub given: Map<String, Value>,
    pub parameters: Parameters,
    /// The field whose values make the groups of rows that are learned from apart.
    pub category: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// What the rows teach about themselves, beside each.
    Both,
    /// A model of the rows, whose id is the answer; with `is_later`, that of the task that makes it.
    Train { is_later: bool },
    /// What the model with this id says about each row.
    Predict(String),
}

impl Learn {
    /// The columns that the command adds; of a training, all that it answers.
    #[must_use]
    pub fn made(&self) -> Vec<Column> {
        let columns: &[(&str, FieldType)] = match (&self.action, self.algorithm) {
            (Action::Train { is_later: true }, _) => &[
                ("task_id", FieldType::Keyword),
                ("status", FieldType::Keyword),
            ],
            (Action::Train { .. }, _) => &[
                ("status", FieldType::Keyword),
                ("model_id", FieldType::Keyword),
            ],
            (_, Algorithm::BatchRcf) => &[
                ("score", FieldType::Double),
                ("anomalous", FieldType::Boolean),
            ],
            (_, Algorithm::FitRcf) => &[
                ("score", FieldType::Double),
                ("anomaly_grade", FieldType::Double),
            ],
            _ => &[("ClusterID", FieldType::Integer)],
        };
        let columns = columns.iter().cloned();
        columns
            .map(|(name, kind)| Column::plain(name, kind))
            .collect()
    }
}
