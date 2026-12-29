//! `cluster.routing.allocation.awareness.balance` (ADR 0458): with it on, each value of a forced awareness attribute gets
//! as many copies of a shard, so the copies of an index must be a multiple of the number of values. Indices whose name
//! starts with a dot may have any number.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/#replica-count-enforcement>

use super::{Defaults, get};
use crate::{
    error::IndexError,
    settings::{AUTO_EXPAND_REPLICAS, IndexSettings, REPLICAS, replicas::auto_expand_bounds},
};

impl Defaults {
    /// What is wrong with `replicas`, or with the most that `expand` asks for.
    fn uneven(self, replicas: u32, expand: Option<&str>) -> Option<String> {
        let whole = |copies: u32| copies.is_multiple_of(self.attributes.max(1));
        let expand = expand.and_then(|text| auto_expand_bounds(text).ok().flatten());
        let (is_even, what) = match expand {
            Some((_, most)) => (
                most.is_none_or(|most| whole(most.saturating_add(1))),
                "max cap on auto expand to be",
            ),
            None => (
                whole(replicas.saturating_add(1)),
                "total copies needs to be",
            ),
        };
        (!is_even).then(|| {
            format!(
                "expected {what} a multiple of total awareness attributes [{}]",
                self.attributes
            )
        })
    }

    /// What is wrong with the copies of an index created with `settings`, or of a template for one.
    fn faults(self, settings: &IndexSettings) -> Vec<String> {
        let expand = settings.auto_expand_replicas.as_deref();
        let replicas = self.uneven(settings.number_of_replicas, expand);
        let search = settings.number_of_search_replicas();
        let search = (!search.is_multiple_of(self.attributes.max(1))).then(|| {
            format!(
                "total search replicas needs to be a multiple of total awareness attributes [{}]",
                self.attributes
            )
        });
        replicas.into_iter().chain(search).collect()
    }

    /// What is wrong with the replicas that `changes` of an index's settings ask for.
    fn fault_of_changes(self, changes: &[(String, Option<String>)]) -> Option<String> {
        let last = |name: &str| {
            let found = changes.iter().rev().find(|(key, _)| key == name);
            found.and_then(|(_, value)| value.as_deref())
        };
        let replicas = last(REPLICAS)?.trim().parse().ok()?;
        self.uneven(replicas, last(AUTO_EXPAND_REPLICAS))
    }
}

/// What is wrong with the copies the `settings` of an index template ask for.
pub(crate) fn faults_of(settings: &IndexSettings) -> Vec<String> {
    get().faults(settings)
}

/// Refuses index `name` with `settings` when its copies are no multiple of what the cluster asks for.
///
/// # Errors
///
/// OpenSearch's `validation_exception`.
pub(crate) fn check(name: &str, settings: &IndexSettings) -> Result<(), IndexError> {
    refuse(name, &get().faults(settings))
}

/// Refuses `changes` of the settings of index `name` as [`check`] does; those that leave the replicas alone pass.
///
/// # Errors
///
/// OpenSearch's `validation_exception`.
pub(crate) fn check_changes(
    name: &str,
    changes: &[(String, Option<String>)],
) -> Result<(), IndexError> {
    let fault = get().fault_of_changes(changes);
    refuse(name, &Vec::from_iter(fault))
}

fn refuse(name: &str, faults: &[String]) -> Result<(), IndexError> {
    if faults.is_empty() || name.starts_with('.') {
        return Ok(());
    }
    let mut error = IndexError::validations(faults);
    error.kind = crate::error::ErrorKind::ValidationException;
    Err(error)
}

#[cfg(test)]
mod tests;
