//! User management and access control modeled on OpenSearch's security plugin: internal users with bcrypt
//! passwords, roles with cluster and index permissions, role mappings, action groups, Dashboards tenants
//! ([`tenants`]), and the built-in roles, action groups and tenant OpenSearch ships. No HTTP: the `edgewit` server puts
//! it in front of its API when `security.enabled` is on (ADR 0032).
//!
//! Users sign in with a password, an API key ([`apitoken`]), a token on their behalf ([`onbehalf`]) or as `config.yml` says ([`authc`]); what is not here
//! is refused rather than ignored where a configuration asks for it. Document- and field-level security and
//! field masking are stated here ([`restriction`], [`mask`]) and applied by the server; so are audit logs ([`audit`],
//! ADR 0076).

#![forbid(unsafe_code)]

pub mod action;
pub mod allowlist;
pub mod apitoken;
pub mod audit;
pub mod authc;
pub mod authn;
pub mod certificate;
mod der;
pub mod files;
#[cfg(test)]
mod fixtures;
pub mod jwt;
pub mod kerberos;
pub mod lockout;
pub mod mask;
pub mod model;
pub mod nodes_dn;
pub mod onbehalf;
pub mod password;
pub mod pattern;
pub mod privileges;
pub mod protection;
pub mod rest;
pub mod restriction;
pub mod statics;
pub mod teams;
pub mod tenancy;
pub mod tenants;
pub mod user;
pub mod validate;

pub use authn::{Security, Subject};
pub use model::{Kind, SecurityConfig};
