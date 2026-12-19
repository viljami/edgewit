//! What Edgewit refuses in a security configuration, whether from files or from the REST API: anything it would
//! otherwise have to ignore. A role with field masking is refused rather than applied without it, since applying it
//! without it would show data the role is meant to hide; so is a `dls` that is not a JSON object, or an `fls` that
//! mixes fields to show and fields to hide.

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

/// A role's `dls` must be a JSON object, its `fls` all fields to show or all fields to hide (`~`), and it may not use
/// field masking.
///
/// # Errors
///
/// The first of them the role breaks.
pub fn role(role: &Role) -> Result<(), String> {
    for grant in &role.index_permissions {
        if let Some(dls) = grant.dls.as_deref().filter(|dls| !dls.trim().is_empty())
            && serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(dls).is_err()
        {
            return Err(format!(
                "dls (document-level security) is not a JSON object: {dls}"
            ));
        }
        if grant
            .fls
            .iter()
            .any(|field| field.trim_start_matches('~').is_empty())
        {
            return Err("fls (field-level security) has an empty field name".to_owned());
        }
        let hidden = grant
            .fls
            .iter()
            .filter(|field| field.starts_with('~'))
            .count();
        if hidden != 0 && hidden != grant.fls.len() {
            return Err(
                "fls (field-level security) mixes fields to show and fields to hide (~); use one or the other"
                    .to_owned(),
            );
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
