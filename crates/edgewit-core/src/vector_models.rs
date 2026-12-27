//! The trained models of vectors (ADR 0442). OpenSearch learns clusters and codes from a sample of vectors, to compare fewer of
//! them or less of each. Edgewit compares every vector, so there is nothing to learn: a model is what its request says of
//! the vectors, and the check that there were enough of them.
//!
//! What a model gives the `knn_vector` fields that name it is kept in `<data_dir>/vector_models.json`, which a cluster publishes and
//! a snapshot holds with the other metadata files. A field keeps what its model gave it, as models never change.
//! <https://docs.opensearch.org/3.10/vector-search/api/knn/#train-a-model>

use std::{collections::BTreeMap, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    atomic_file,
    error::{ErrorKind, IndexError, numbered},
    vector::{DataType, Space},
};

mod encoder;
mod method;
mod model;
mod training;

pub use method::Definition;
pub use model::{MAPPINGS, Model, State, shown};
pub use training::Training;

/// Where the models are kept, under `data_dir`.
pub const FILE: &str = "vector_models.json";

/// What a field takes from its model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trained {
    pub dimension: usize,
    pub data_type: DataType,
    pub space: Space,
    /// Whether a sketch of each vector is kept and compared first.
    pub sketched: bool,
}

/// The trained models by id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Models(BTreeMap<String, Trained>);

impl Models {
    /// Those in `data_dir`; none when it has no file.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn load(data_dir: &Path) -> io::Result<Self> {
        match atomic_file::read(&data_dir.join(FILE)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err),
        }
    }

    /// Replaces the file in `data_dir`.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn save(&self, data_dir: &Path) -> io::Result<()> {
        atomic_file::write(data_dir, FILE, &serde_json::to_vec(self)?)
    }

    /// The model `id`, once it is trained.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<Trained> {
        self.0.get(id).copied()
    }

    pub fn put(&mut self, id: &str, trained: Trained) {
        self.0.insert(id.to_owned(), trained);
    }

    pub fn remove(&mut self, id: &str) {
        self.0.remove(id);
    }
}

/// OpenSearch's error for parameters that do not go together.
fn invalid(why: impl Into<String>) -> IndexError {
    IndexError::of(ErrorKind::ValidationException, numbered(&[why.into()]))
}

#[cfg(test)]
mod tests;
