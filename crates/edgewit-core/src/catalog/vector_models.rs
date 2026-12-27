//! The trained models of vectors and the fields that name them (ADR 0442). The models have a file of their own; a field keeps
//! what its model gives it, from when both are there.

use std::{
    io,
    path::Path,
    sync::{Arc, Mutex},
};

use super::{Catalog, Indices, lock};
use crate::{
    error::IndexError,
    vector_models::{Models, Trained},
};

/// The models as they are now. Change them only with the indices locked.
#[derive(Debug, Default)]
pub(super) struct VectorModels(Mutex<Arc<Models>>);

impl VectorModels {
    fn current(&self) -> Arc<Models> {
        Arc::clone(&lock(&self.0))
    }

    /// Reads the file again, for `indices` just read from theirs.
    pub(super) fn reload(&self, data_dir: &Path, indices: &mut Indices) -> io::Result<()> {
        *lock(&self.0) = Arc::new(Models::load(data_dir)?);
        self.fit(indices);
        Ok(())
    }

    /// Gives the fields of `indices` that wait for their model what it gives them, when it is there.
    pub(super) fn fit(&self, indices: &mut Indices) {
        let models = self.current();
        for meta in indices.values_mut() {
            meta.mappings.learn(&models);
        }
    }
}

impl Catalog {
    /// Has the fields that name the model `id`, those there are and new ones, take what it gives.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn put_vector_model(&self, id: &str, trained: Trained) -> Result<(), IndexError> {
        let mut indices = self.lock();
        let mut models = Models::clone(&self.vector_models.current());
        models.put(id, trained);
        models.save(&self.dir)?;
        *lock(&self.vector_models.0) = Arc::new(models);
        let next = indices.clone();
        self.replace(&mut indices, next)
    }

    /// Forgets the model `id`, unless indices have fields that name it: those are what it gives.
    ///
    /// # Errors
    ///
    /// `i_o_exception`.
    pub fn remove_vector_model(&self, id: &str) -> Result<Vec<String>, IndexError> {
        let indices = self.lock();
        let users = indices
            .values()
            .filter(|meta| meta.mappings.names_model(id));
        let users: Vec<String> = users.map(|meta| meta.name.clone()).collect();
        if users.is_empty() {
            let mut models = Models::clone(&self.vector_models.current());
            models.remove(id);
            models.save(&self.dir)?;
            *lock(&self.vector_models.0) = Arc::new(models);
        }
        Ok(users)
    }
}

#[cfg(test)]
mod tests;
