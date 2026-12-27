//! Lets the calls of a model through as often as its limit, and that of the user in its controller, allow (ADR 0373).

use std::{
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

use edgewit_ml::{
    Refusal,
    limit::{Buckets, Limit},
    registry::Registry,
};

/// What this node has let through.
#[derive(Debug, Default)]
pub struct Limits {
    buckets: Mutex<Buckets>,
    /// How many nodes the cluster has, which share every limit; 0 for a node of its own.
    nodes: AtomicUsize,
}

/// Who calls which model.
#[derive(Debug, Clone, Copy)]
pub struct Asking<'a> {
    pub registry: &'a Registry,
    pub model: &'a str,
    /// The name of the user, when security is on.
    pub user: Option<&'a str>,
}

impl Limits {
    /// Notes how many nodes share the limits.
    pub(crate) fn share(&self, nodes: usize) {
        self.nodes.store(nodes, Ordering::Relaxed);
    }

    /// Forgets the models that `registry` does not have.
    pub(super) fn keep(&self, registry: &Registry) {
        let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        buckets.keep(|id| registry.models.get(id).is_some());
    }

    /// Counts a request to the model that `call` names.
    ///
    /// # Errors
    ///
    /// 429 when it was called too often.
    pub(super) fn check(&self, call: Asking) -> Result<(), Refusal> {
        let (of_model, of_user) = call.registry.limits(call.model, call.user);
        let nodes = self.nodes.load(Ordering::Relaxed);
        let is_free = |user: Option<&str>, limit: Option<&Limit>| {
            limit.is_none_or(|limit| {
                let whose = (call.model.to_owned(), user.map(str::to_owned));
                let mut buckets = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
                buckets.take(whose, limit, nodes, Instant::now())
            })
        };
        let refused = |reason| Err(Refusal::status(429, reason));
        if !is_free(None, of_model) {
            return refused("Request is throttled at model level.");
        }
        if !is_free(call.user, of_user) {
            return refused(
                "Request is throttled at user level. If you think there's an issue, please contact your cluster admin.",
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
