//! Which events the audit configuration lets through, and what of a request they keep, as the plugin's
//! `checkRestFilter`, `checkTransportFilter` and `AuditMessage` decide it. Users, requests and headers are matched as
//! the plugin's `WildcardMatcher` matches them ([`crate::pattern`]).

use super::{AuditConfig, Category, compliance::Watch};
use crate::pattern::Patterns;

/// The header the plugin leaves out with `exclude_sensitive_headers`, matched in any case.
const AUTHORIZATION: &str = "authorization";

/// An audit configuration with its patterns compiled.
#[derive(Debug, Clone)]
pub struct Rules {
    config: AuditConfig,
    users: Patterns,
    requests: Patterns,
    headers: Patterns,
    url_params: Patterns,
    watch: Watch,
}

impl Rules {
    #[must_use]
    pub fn new(config: AuditConfig) -> Self {
        let compile = |list: &[String]| Patterns::new(list.iter().map(String::as_str));
        Self {
            users: compile(&config.audit.ignore_users),
            requests: compile(&config.audit.ignore_requests),
            headers: compile(&config.audit.ignore_headers),
            url_params: compile(&config.audit.ignore_url_params),
            watch: Watch::new(&config.compliance),
            config,
        }
    }

    #[must_use]
    pub fn config(&self) -> &AuditConfig {
        &self.config
    }

    /// The compliance settings, compiled; they apply only while the configuration is enabled.
    #[must_use]
    pub fn compliance(&self) -> &Watch {
        &self.watch
    }

    /// Whether the configuration a node started with is recorded (`compliance.external_config`).
    #[must_use]
    pub fn external_config(&self) -> bool {
        let compliance = &self.config.compliance;
        self.config.enabled && compliance.enabled && compliance.external_config
    }

    /// Whether a REST-layer event of `category` for `user` on `path` is recorded.
    #[must_use]
    pub fn rest(&self, category: Category, user: &str, path: &str) -> bool {
        let filter = &self.config.audit;
        self.config.enabled
            && filter.layers.enable_rest
            && !self.users.matches(user)
            && !self.requests.matches(path)
            && !filter.disabled_categories.contains(&category)
            && !filter.disabled_rest_categories.contains(&category)
    }

    /// Whether a transport-layer event of `category` for `user` running `action` (a request of `request_type`) is
    /// recorded. `internal:` actions never are.
    #[must_use]
    pub fn transport(
        &self,
        category: Category,
        user: &str,
        action: &str,
        request_type: Option<&str>,
    ) -> bool {
        let filter = &self.config.audit;
        self.config.enabled
            && filter.layers.enable_transport
            && !action.starts_with("internal:")
            && !self.users.matches(user)
            && !self.requests.matches(action)
            && !request_type.is_some_and(|kind| self.requests.matches(kind))
            && !filter.disabled_categories.contains(&category)
            && !filter.disabled_transport_categories.contains(&category)
    }

    /// Whether an event shows the header `name`: not one of `ignore_headers`, and not `Authorization` while
    /// `exclude_sensitive_headers` is on.
    #[must_use]
    pub fn keeps_header(&self, name: &str) -> bool {
        let sensitive =
            self.config.audit.exclude_sensitive_headers && name.eq_ignore_ascii_case(AUTHORIZATION);
        !sensitive && !self.headers.matches(name)
    }

    /// Whether an event shows the URL parameter `name`.
    #[must_use]
    pub fn keeps_param(&self, name: &str) -> bool {
        !self.url_params.matches(name)
    }

    /// Whether events hold the request body (`log_request_body`).
    #[must_use]
    pub fn logs_body(&self) -> bool {
        self.config.audit.detail.log_request_body
    }

    /// Whether each operation of a `_bulk` has events of its own (`resolve_bulk_requests`).
    #[must_use]
    pub fn resolves_bulk(&self) -> bool {
        self.config.audit.detail.resolve_bulk_requests
    }

    /// Whether events name the indices of a request (`resolve_indices`). The plugin stops only when bodies are off
    /// too.
    #[must_use]
    pub fn resolves_indices(&self) -> bool {
        self.config.audit.detail.resolve_indices || self.config.audit.detail.log_request_body
    }
}

#[cfg(test)]
mod tests;
