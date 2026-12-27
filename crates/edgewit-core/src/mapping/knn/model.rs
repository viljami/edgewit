//! A `knn_vector` field that is what a trained model says (ADR 0442).

use serde::{Deserialize, Serialize};

use super::KnnField;
use crate::{
    error::{ErrorKind, IndexError},
    mapping::{FieldType, Mappings, Properties},
    vector_models::{Models, Trained},
};

/// The model that a field names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfModel {
    pub id: String,
    /// What it gives the field; `None` until it is trained.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trained: Option<Trained>,
}

impl OfModel {
    pub fn named(id: String) -> Self {
        Self { id, trained: None }
    }
}

impl KnnField {
    /// Refuses the field `name` when it names a model and says itself what the model does.
    pub(super) fn check_model(&self, name: &str) -> Result<(), IndexError> {
        if self.model.is_none() {
            return Ok(());
        }
        let refused = |why: String| Err(IndexError::illegal_argument(why));
        if self.method.is_some() {
            return refused(format!(
                "Method and model can not be both specified in the mapping: {name}"
            ));
        }
        if self.dimension != 0 {
            return refused(format!(
                "Cannot specify both a modelId and dimension in the mapping: {name}"
            ));
        }
        if self.space_type.is_some() {
            return refused(
                "TopLevel Space type and model can not be both specified in the mapping".to_owned(),
            );
        }
        Ok(())
    }

    /// Whether a model says what its vectors are, and not the field.
    pub(in crate::mapping) fn names_a_model(&self) -> bool {
        self.model.is_some()
    }

    /// Refuses a field whose model is not trained: nobody knows what its vectors are.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_state_exception`.
    pub fn ready(&self) -> Result<(), IndexError> {
        match &self.model {
            Some(OfModel { id, trained: None }) => Err(IndexError::of(
                ErrorKind::IllegalStateException,
                format!("Model ID '{id}' is not created."),
            )),
            _ => Ok(()),
        }
    }

    /// What its model gives it.
    pub(super) fn trained(&self) -> Option<Trained> {
        self.model.as_ref().and_then(|model| model.trained)
    }
}

impl Mappings {
    /// Gives the fields that wait for their model what it gives them, when it is one of `models`.
    pub(crate) fn learn(&mut self, models: &Models) {
        each(&mut self.properties, &mut |model| {
            if model.trained.is_none() {
                model.trained = models.get(&model.id);
            }
        });
    }

    /// Whether a field names the model `id`.
    pub(crate) fn names_model(&self, id: &str) -> bool {
        names(&self.properties, id)
    }
}

fn each(properties: &mut Properties, change: &mut impl FnMut(&mut OfModel)) {
    for field in properties.values_mut() {
        let (main, fields) = field.parts_mut();
        match main {
            FieldType::Object(inner) => each(inner, change),
            FieldType::Text(text) => each(&mut text.fields, change),
            FieldType::Knn(field) => field.model.iter_mut().for_each(&mut *change),
            _ => {}
        }
        if let Some(fields) = fields {
            each(fields, change);
        }
    }
}

fn names(properties: &Properties, id: &str) -> bool {
    properties.values().any(|field| {
        let here = match field.main() {
            FieldType::Object(inner) => names(inner, id),
            FieldType::Knn(knn) => knn.model.as_ref().is_some_and(|model| model.id == id),
            _ => false,
        };
        here || names(field.fields(), id)
    })
}
