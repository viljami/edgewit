//! User management and access control modeled on OpenSearch's security plugin: internal users with bcrypt
//! passwords, roles with cluster and index permissions, role mappings, action groups, Dashboards tenants
//! ([`tenants`]), and the built-in roles, action groups and tenant OpenSearch ships. No HTTP: the `edgewit` server puts
//! it in front of its API when `security.enabled` is on (ADR 0032).
//!
//! What is not here, and is refused rather than ignored where a configuration could ask for it: authentication other
//! than HTTP Basic against internal users, API keys ([`apitoken`]) and JSON Web Tokens ([`jwt`]): LDAP, OIDC, SAML,
//! client certificates, Kerberos. Document- and field-level security and field
//! masking are stated here ([`restriction`], [`mask`]) and applied by the server; so are audit logs ([`audit`],
//! ADR 0076).

#![forbid(unsafe_code)]

pub mod action;
pub mod apitoken;
pub mod audit;
pub mod authc;
pub mod authn;
mod der;
pub mod files;
#[cfg(test)]
mod fixtures;
pub mod jwt;
pub mod lockout;
pub mod mask;
pub mod model;
pub mod password;
pub mod pattern;
pub mod privileges;
pub mod rest;
pub mod restriction;
pub mod statics;
pub mod tenancy;
pub mod tenants;
pub mod user;
pub mod validate;

pub use authn::{Security, Subject};
pub use model::{Kind, SecurityConfig};
