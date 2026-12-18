//! What Edgewit refuses in a security configuration, whether from files or from the REST API: anything it would
//! otherwise have to ignore. A role with document- or field-level security, or field masking, is refused rather than
//! applied without them, since applying it without them would show data the role is meant to hide.

use crate::{
    files::LoadError,
    model::{InternalUser, Kind, Role, SecurityConfig},
    password,
};

/// Checks every user and role of `config`.
///
/// # Errors
///
/// The first entry [`user`] or [`role`] refuses, with its file and name.
pub fn config(config: &SecurityConfig) -> Result<(), LoadError> {
    for (name, entry) in &config.internal_users {
        user(entry).map_err(|reason| in_file(Kind::InternalUsers, name, &reason))?;
    }
    for (name, entry) in &config.roles {
        role(entry).map_err(|reason| in_file(Kind::Roles, name, &reason))?;
    }
    Ok(())
}

fn in_file(kind: Kind, name: &str, reason: &str) -> LoadError {
    LoadError(format!(
        "{}: {} [{name}]: {reason}",
        kind.file_name(),
        kind.resource_name()
    ))
}

/// A user needs a bcrypt hash.
///
/// # Errors
///
/// What is wrong with the hash. The message never contains it.
pub fn user(user: &InternalUser) -> Result<(), String> {
    if user.hash.is_empty() {
        return Err("hash is missing: every internal user needs a bcrypt password hash".to_owned());
    }
    if !password::is_supported(&user.hash) {
        return Err(
            "hash is not a bcrypt hash ($2a$, $2b$ or $2y$): Edgewit checks only bcrypt".to_owned(),
        );
    }
    Ok(())
}

/// A role may not use document-level security, field-level security or field masking.
///
/// # Errors
///
/// The first of them the role sets.
pub fn role(role: &Role) -> Result<(), String> {
    for grant in &role.index_permissions {
        if grant
            .dls
            .as_deref()
            .is_some_and(|dls| !dls.trim().is_empty())
        {
            return Err(unsupported("dls (document-level security)"));
        }
        if !grant.fls.is_empty() {
            return Err(unsupported("fls (field-level security)"));
        }
        if !grant.masked_fields.is_empty() {
            return Err(unsupported("masked_fields (field masking)"));
        }
    }
    Ok(())
}

fn unsupported(what: &str) -> String {
    format!(
        "{what} is not supported by Edgewit; remove it, or the role would show what it is meant to hide"
    )
}

#[cfg(test)]
mod tests;
