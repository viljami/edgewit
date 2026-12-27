//! All groups of a cluster.

use edgewit_core::error::{ErrorKind, IndexError};
use serde::{Deserialize, Serialize};

use crate::{
    asked::Asked,
    group::{Group, check_name},
    limits::check_total,
};

/// The groups, in the order of their names.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Groups(Vec<Group>);

fn missing(name: &str) -> IndexError {
    IndexError::of(
        ErrorKind::ResourceNotFoundException,
        format!("No WorkloadGroup exists with the provided name: {name}"),
    )
}

impl Groups {
    pub fn iter(&self) -> impl Iterator<Item = &Group> {
        self.0.iter()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The group with this id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Group> {
        self.0.iter().find(|group| group.id == id)
    }

    /// The group called `name`.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for a name that no group can have, and its 404.
    pub fn named(&self, name: &str) -> Result<&Group, IndexError> {
        check_name(name)?;
        let found = self.0.iter().find(|group| group.name == name);
        found.ok_or_else(|| missing(name))
    }

    /// Adds the group that `asked` describes, called `id`, unless there are `most` already.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for a group that cannot be, one too many, and a name or a share that is taken.
    pub fn create(
        &mut self,
        asked: Asked,
        (id, now): (String, i64),
        most: usize,
    ) -> Result<&Group, IndexError> {
        let group = Group::new(asked, id, now)?;
        if self.0.len() >= most {
            return Err(IndexError::of(
                ErrorKind::IllegalStateException,
                format!("Can't create more than {most} WorkloadGroups in the system."),
            ));
        }
        let place = self
            .0
            .binary_search_by(|other| other.name.cmp(&group.name))
            .err();
        let Some(place) = place else {
            return Err(IndexError::illegal_argument(format!(
                "WorkloadGroup with name {} already exists. Not creating a new one.",
                group.name
            )));
        };
        check_total(&group.limits, &self.0.iter().map(|other| &other.limits))?;
        self.0.insert(place, group);
        Ok(&self.0[place])
    }

    /// Changes the group called `name` as `asked` describes.
    ///
    /// # Errors
    ///
    /// OpenSearch's 404 without the group, and its 400 for a change that cannot be.
    pub fn update(&mut self, name: &str, asked: Asked, now: i64) -> Result<&Group, IndexError> {
        let place = self.place(name)?;
        let limits = asked.limits.clone().unwrap_or_default();
        let others = self.0.iter().filter(|other| other.name != name);
        check_total(&limits, &others.map(|other| &other.limits))?;
        self.0[place] = self.0[place].changed(asked, now)?;
        Ok(&self.0[place])
    }

    /// Removes the group called `name`.
    ///
    /// # Errors
    ///
    /// OpenSearch's 404 without it.
    pub fn delete(&mut self, name: &str) -> Result<Group, IndexError> {
        let place = self.place(name)?;
        Ok(self.0.remove(place))
    }

    fn place(&self, name: &str) -> Result<usize, IndexError> {
        let found = self.0.iter().position(|group| group.name == name);
        found.ok_or_else(|| missing(name))
    }
}

#[cfg(test)]
mod tests;
