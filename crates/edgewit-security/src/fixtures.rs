//! Test values shared by this crate's unit tests. All of them are obviously fake.

pub mod certificate;

use crate::{SecurityConfig, files::parse, model::Kind, statics};

/// The password of every test user.
pub const PASSWORD: &str = "test-password";

/// A bcrypt hash of [`PASSWORD`] with 4 rounds, so tests stay fast.
pub const HASH: &str = "$2b$04$kvQPRrRp1LwUqzrRiFrPM.sKVcgLzfN4eU9FDAxiVI6CkPnOvOefS";

/// A configuration from the bodies of the four YAML files (without `_meta`), with the built-in roles.
#[must_use]
pub fn config(users: &str, roles: &str, mapping: &str, groups: &str) -> SecurityConfig {
    let file = |kind: Kind, body: &str| {
        format!(
            "_meta:\n  type: {}\n  config_version: 2\n{body}",
            kind.meta_type()
        )
    };
    let mut config = SecurityConfig {
        internal_users: parse(Kind::InternalUsers, &file(Kind::InternalUsers, users))
            .expect("users"),
        roles: parse(Kind::Roles, &file(Kind::Roles, roles)).expect("roles"),
        roles_mapping: parse(Kind::RolesMapping, &file(Kind::RolesMapping, mapping))
            .expect("mapping"),
        action_groups: parse(Kind::ActionGroups, &file(Kind::ActionGroups, groups))
            .expect("groups"),
        tenants: std::collections::BTreeMap::new(),
    };
    statics::add(&mut config).expect("statics");
    config
}
